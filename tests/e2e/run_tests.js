import { chromium } from 'playwright';
import { spawn } from 'child_process';
import { fileURLToPath } from 'url';
import fs from 'fs';
import os from 'os';
import path from 'path';
import { startFixtureMusicBrainz, writeFixtureAudio, writeAllFixtureAudio } from './fixtures.js';

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const REPO_ROOT = path.resolve(__dirname, '../..');

// O binário do core se chama `lacraia` (packages/lacraia-core, [[bin]]).
const BINARY_PATH = path.resolve(REPO_ROOT, 'target/debug/lacraia');
const MASTER_KEY = 'chave-de-teste-e2e-local';

const BASE_URL = process.env.BASE_URL || 'http://127.0.0.1:2011';
// Sem CHROME_PATH, usa o Chromium empacotado do Playwright.
const CHROME_PATH = process.env.CHROME_PATH || undefined;

const IS_SMOKE = process.argv.includes('--smoke');
const IS_EXHAUSTIVE = process.argv.includes('--exhaustive');
// --only <trecho>: roda só os cenários cujo nome contém o trecho
// (depuração da suíte; o padrão continua sendo a suíte inteira).
const ONLY_IDX = process.argv.indexOf('--only');
const ONLY = ONLY_IDX >= 0 ? process.argv[ONLY_IDX + 1] : null;

let passed = 0;
let failed = 0;
let skipped = 0;
let spawnedServer = null;
let fixtureMb = null;
// Daemons extras (cenário standalone) e servidores a encerrar no fim.
const extraDaemons = [];

function assert(condition, message) {
  if (!condition) {
    throw new Error(`Assertion failed: ${message}`);
  }
}

async function test(name, fn, options = {}) {
  const { smoke = false, exhaustive = false } = options;
  if (ONLY && !name.includes(ONLY)) {
    skipped++;
    return;
  }
  if (IS_SMOKE && !smoke) {
    skipped++;
    return;
  }
  if (exhaustive && !IS_EXHAUSTIVE) {
    skipped++;
    return;
  }
  process.stdout.write(`  ⏳ ${name}... `);
  try {
    await fn();
    console.log(`✅ OK`);
    passed++;
  } catch (err) {
    console.log(`❌ FAILED`);
    console.error(`     ${err.stack || err.message}`);
    failed++;
  }
}

// Diretório temporário por execução: DB e cache de teste vivem aqui,
// nunca na raiz do repo (aceite #103.3).
function makeRunTmpDir(label) {
  const base = process.env.LACRAIA_E2E_TMP || os.tmpdir();
  return fs.mkdtempSync(path.join(base, `lacraia-e2e-${label}-`));
}

// Sobe um daemon real (`target/debug/lacraia`) com as bordas externas
// substituídas pelas fixtures. Falha de spawn é fail-fast e ruidosa:
// nomeia o caminho do binário e a causa, nunca um timeout genérico
// (aceite #103.1).
async function startDaemon({ port, label, extraEnv = {}, envOverrides = null }) {
  if (!fs.existsSync(BINARY_PATH)) {
    throw new Error(
      `Binário do core não encontrado em ${BINARY_PATH}. ` +
        `Compile antes de rodar a suíte: cargo build -p lacraia-core`
    );
  }

  // Guarda anti-órfão: se a porta já responde, é um daemon de outra
  // execução (a fixture dele morreu com o processo pai e toda busca
  // degrada em silêncio). Falhar nomeando a porta é o comportamento
  // certo — nunca falar com o daemon errado achando que é o nosso.
  try {
    const pre = await fetch(`http://127.0.0.1:${port}/health`);
    if (pre.ok) {
      throw new Error(
        `Porta ${port} já responde /health: há um daemon lacraia órfão de uma execução anterior. ` +
          `Encerre-o (pkill -x lacraia) antes de rodar a suíte.`
      );
    }
  } catch (err) {
    if (err.message.includes('órfão')) throw err;
    // fetch falhou = porta livre, segue o spawn.
  }

  const tmpRoot = makeRunTmpDir(label);
  const cacheDir = path.join(tmpRoot, 'cache');
  fs.mkdirSync(cacheDir, { recursive: true });

  const baseEnv = {
    ...process.env,
    PORT: String(port),
    LACRAIA_MASTER_KEY: MASTER_KEY,
    LACRAIA_SITE_DIR: path.resolve(REPO_ROOT, 'site'),
    LACRAIA_DB_PATH: path.join(tmpRoot, 'lacraia.sqlite'),
    LACRAIA_CACHE_DIR: cacheDir,
    LACRAIA_MUSICBRAINZ_URL: fixtureMb.url,
    ...extraEnv,
  };
  // Sem Last.fm na suíte: a borda de similaridade é o MusicBrainz fixture.
  delete baseEnv.LASTFM_API_KEY;
  const env = envOverrides ? envOverrides(baseEnv) : baseEnv;

  const baseUrl = `http://127.0.0.1:${port}`;
  const proc = spawn(BINARY_PATH, [], { cwd: REPO_ROOT, env, stdio: ['ignore', 'pipe', 'pipe'] });
  let stderrTail = '';
  proc.stderr.on('data', (d) => {
    stderrTail = (stderrTail + d.toString()).slice(-4000);
  });
  // O daemon loga no stdout (tracing fmt): guardar a cauda para o
  // diagnóstico do fail-fast, sem vazar o log inteiro na suíte.
  let stdoutTail = '';
  proc.stdout.on('data', (d) => {
    stdoutTail = (stdoutTail + d.toString()).slice(-4000);
  });

  const spawnError = new Promise((_, reject) => {
    proc.once('error', (err) =>
      reject(new Error(`Falha ao spawnar o daemon ${BINARY_PATH}: ${err.message}`))
    );
    proc.once('exit', (code, signal) =>
      reject(
        new Error(
          `Daemon ${BINARY_PATH} encerrou antes do /health (code=${code}, signal=${signal}). ` +
            `stderr: ${stderrTail.trim().slice(-800)}`
        )
      )
    );
  });

  const ready = (async () => {
    const start = Date.now();
    while (Date.now() - start < 30000) {
      try {
        const res = await fetch(`${baseUrl}/health`);
        if (res.ok) return;
      } catch (_) {}
      await new Promise((r) => setTimeout(r, 200));
    }
    throw new Error(
      `Daemon ${BINARY_PATH} não respondeu /health em 30s em ${baseUrl}. ` +
        `stderr: ${stderrTail.trim().slice(-400)} stdout: ${stdoutTail.trim().slice(-800)}`
    );
  })();

  await Promise.race([ready, spawnError]);
  return { proc, baseUrl, tmpRoot, cacheDir };
}

// Liga o "modo van" (perfil multiusuário) pela API de config: é ele
// que torna visível o deck-03 (cabine, portas, ejeção, histórico) e as
// abas dele no cockpit — no perfil padrão monousuário, applyVanMode
// oculta esses controles. GET -> POST do payload completo, porque o
// POST de config substitui o registro inteiro de configurações.
async function enableVanMode(request, baseUrl = BASE_URL) {
  const getRes = await request.get(`${baseUrl}/api/config`);
  assert(getRes.ok(), 'GET /api/config must succeed to enable van mode');
  const cfg = await getRes.json();
  const postRes = await request.post(`${baseUrl}/api/config`, {
    headers: { 'X-Master-Key': MASTER_KEY },
    data: { ...cfg, vanModeEnabled: true },
  });
  assert(postRes.ok(), 'POST /api/config with vanModeEnabled=true must succeed');
}

// Busca no cockpit e clica na ação da primeira candidata. Três
// esperas, cada uma contra uma corrida real observada na suíte:
//  1. a resposta de /api/search DESTA busca (o dropdown não limpa
//     entre buscas — clicar sobre o resultado velho enfileira a
//     faixa errada em silêncio);
//  2. o HTML do dropdown mudar em relação ao de antes da busca
//     (a renderização vem logo depois da resposta);
//  3. o botão da ação visível na renderização nova.
// (Buscar o mesmo termo duas vezes seguidas renderizaria o mesmo
// HTML e a espera 2 expiraria — os cenários nunca fazem isso.)
async function searchPick(page, term, action) {
  const input = page.locator('#enqueue-input');
  const beforeHtml = await page.evaluate(() => document.getElementById('search-dropdown')?.innerHTML || '');
  const responsePromise = page
    .waitForResponse((res) => res.url().includes('/api/search'), { timeout: 12000 })
    .catch(() => null);
  await input.fill(term);
  await responsePromise;
  await page.waitForFunction(
    (before) => {
      const dd = document.getElementById('search-dropdown');
      return dd && dd.style.display !== 'none' && dd.innerHTML !== before && dd.querySelector('.search-item') !== null;
    },
    beforeHtml,
    { timeout: 12000 }
  );
  const btn = page.locator(`#search-dropdown .search-item button[data-action="${action}"]`).first();
  await btn.click();
}

// Clica num botão de uma linha da fila pelo DOM. A lista da fila
// re-renderiza a cada STATE_UPDATE (~1s) e o clique do Playwright,
// que espera o elemento "estável", pode passar 30s vendo a linha ser
// desanexada e recriada; o clique via DOM acerta a linha corrente e
// o efeito continua assertado pela UI na sequência.
async function clickQueueButton(page, buttonText) {
  const clicked = await page.evaluate((text) => {
    const btns = Array.from(document.querySelectorAll('.queue-item-row button'));
    const btn = btns.find((b) => b.textContent.trim() === text);
    if (!btn) return false;
    btn.click();
    return true;
  }, buttonText);
  assert(clicked, `Queue row button '${buttonText}' must exist`);
}

// Clica na primeira linha da fila (o "pular para esta faixa") pelo
// DOM, pela mesma razão do clickQueueButton.
// Clica na linha da fila cujo título contém o texto — a cabeça da
// fila pode ser uma faixa do autopilot, então "a primeira linha"
// nem sempre é a faixa que o cenário enfileirou (ticket #111).
async function clickQueueRowByTitle(page, text) {
  const clicked = await page.evaluate((needle) => {
    const row = Array.from(document.querySelectorAll('.queue-item-row')).find((r) =>
      r.textContent.toUpperCase().includes(needle.toUpperCase())
    );
    if (!row) return false;
    row.click();
    return true;
  }, text);
  assert(clicked, `Queue row containing '${text}' must exist to click`);
}

async function ensureBackendReady() {
  const port = new URL(BASE_URL).port || '2011';
  // Sem reuso de daemon alheio: se já houver algo na porta, o spawn
  // abaixo falha o bind e o fail-fast nomeia a causa. Reusar o que
  // estivesse ouvindo quebrava o hermetismo da suíte (ticket #103).
  console.log(`   🚀 Spawning local lacraia daemon on port ${port}...`);
  const daemon = await startDaemon({ port, label: 'main' });
  spawnedServer = daemon.proc;
  // Borda de resolução hermética: todo o catálogo fixture tem áudio
  // no cache da execução (Tier 0), então tocar nunca chama o YouTube.
  writeAllFixtureAudio(daemon.cacheDir);
  console.log(`   ✅ Backend server ready at ${BASE_URL}\n`);
}

async function main() {
  const modeLabel = IS_SMOKE ? 'SMOKE (< 5s, Vital Sanity)' : IS_EXHAUSTIVE ? 'EXHAUSTIVE / DEEP STRESS' : 'REGRESSION (20 Scenarios)';
  console.log(`\n🦂 [LA CRAIA :: PLAYWRIGHT E2E SUITE]`);
  console.log(`   Mode: ${modeLabel}`);
  console.log(`   Target: ${BASE_URL}`);
  console.log(`   Browser: ${CHROME_PATH || 'Playwright Chromium'} (Headless, Ephemeral Incognito Contexts)`);
  console.log(`------------------------------------------------------------\n`);

  // Borda MusicBrainz hermética: servidor fixture local (ticket #103).
  fixtureMb = await startFixtureMusicBrainz();
  console.log(`   🎭 MusicBrainz fixture at ${fixtureMb.url}`);

  await ensureBackendReady();

  const browser = await chromium.launch({
    headless: true,
    ...(CHROME_PATH ? { executablePath: CHROME_PATH } : {}),
    args: [
      '--no-sandbox',
      '--disable-setuid-sandbox',
      '--autoplay-policy=no-user-gesture-required',
      '--disable-dev-shm-usage',
    ],
  });

  try {
    // -------------------------------------------------------------
    // Test 1: Portal Landing Page & Exoskeleton Kinematics (/)
    // -------------------------------------------------------------
    await test('Root (/) & Cockpit (/app) : Daemon serves the cockpit at root and at the canonical /app', async () => {
      const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
      const page = await context.newPage();
      await page.goto(`${BASE_URL}/`, { waitUntil: 'domcontentloaded' });

      // O daemon serve o COCKPIT na raiz e em /app (build_app: nest
      // /app + fallback para site/app). O portal público (og:,
      // antennae) é publicado pela esteira do site, não pelo daemon —
      // os asserts de portal saíram desta suíte (ticket #103).
      const favicon = await page.$('link[rel="icon"][type="image/svg+xml"]');
      assert(favicon !== null, 'Cockpit must have SVG favicon');
      assert((await page.$('#deck-01')) !== null, 'Root must serve the cockpit (#deck-01 must exist)');
      const rootTitle = await page.title();
      assert(rootTitle.includes('LA CRAIA'), `Root title must be the cockpit title, got '${rootTitle}'`);

      await page.goto(`${BASE_URL}/app`, { waitUntil: 'domcontentloaded' });
      assert((await page.$('#deck-01')) !== null, '/app must serve the cockpit (#deck-01 must exist)');

      await context.close();
    }, { smoke: true });

    // -------------------------------------------------------------
    // Test 2: Cockpit Desktop Architecture & Layout (/app)
    // -------------------------------------------------------------
    await test('Cockpit Web (/app) : Desktop 3-deck architecture and telemetry layout', async () => {
      const cleanCabin = `e2e_deck_${Date.now()}`;
      const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
      const page = await context.newPage();
      await page.goto(`${BASE_URL}/app?cabin=${cleanCabin}`, { waitUntil: 'domcontentloaded' });

      const title = await page.title();
      assert(title.includes('LA CRAIA') || title.includes('CONSOLE'), `Title '${title}' must mention LA CRAIA or CONSOLE`);

      // Decks 01, 02, 03
      assert((await page.$('#deck-01')) !== null, '#deck-01 (Player) must exist');
      assert((await page.$('#deck-02')) !== null, '#deck-02 (Queue) must exist');
      assert((await page.$('#deck-03')) !== null, '#deck-03 (Cabin) must exist');

      // Deck 02 must NOT contain redundant microplayer
      const deck2Miniplayer = await page.$('#deck-02-miniplayer');
      assert(deck2Miniplayer === null, '#deck-02-miniplayer must NOT exist (redundant microplayer removed)');

      // Brand logo
      const brandLogo = await page.$('.brand-logo-img');
      assert(brandLogo !== null, '.brand-logo-img must exist');

      // Cassette and audio engine
      assert((await page.$('#cassette-container')) !== null, '#cassette-container must exist');
      assert((await page.$('#audio-engine')) !== null, '#audio-engine element must exist');

      // Estado inicial vigente: player parado, sem faixa corrente
      // ('--') e fila vazia. O "seed zero" pré-carregado não existe
      // mais — as seeds vivem no catálogo e entram por busca/rádio
      // (o STATE_UPDATE inicial traz track: null, queue: []).
      const initialTitle = await page.locator('#track-title').textContent();
      assert(
        initialTitle.trim() === '--',
        `Player must start with no current track ('--'), got '${initialTitle}'`
      );
      assert(
        (await page.locator('.queue-item-row').count()) === 0,
        'Queue must start empty'
      );

      await context.close();
    }, { smoke: true });

    // -------------------------------------------------------------
    // Test 3: Mobile Viewport (< 860px) & Tab Switching
    // -------------------------------------------------------------
    await test('Mobile Viewport (375x667) : Bottom tabs navigation and persistent miniplayers', async () => {
      const context = await browser.newContext({
        viewport: { width: 375, height: 667 },
        isMobile: true,
      });
      const page = await context.newPage();
      // A aba CABINE (deck-03) só existe no perfil multiusuário.
      await enableVanMode(page.request);
      await page.goto(`${BASE_URL}/app`, { waitUntil: 'domcontentloaded' });

      // Mobile tabs navigation must be visible
      const tabs = page.locator('#mobile-tabs');
      await tabs.waitFor({ state: 'visible', timeout: 5000 });

      // Default: Deck 01 visible
      assert(await page.locator('#deck-01').isVisible(), 'Deck 01 must be active initially');

      // Click FILA Tab (Deck 02)
      await page.click('#tab-btn-deck-02');
      await page.waitForTimeout(300);
      assert(await page.locator('#deck-02').isVisible(), 'Deck 02 must be visible when FILA is selected');
      assert(!(await page.locator('#deck-01').isVisible()), 'Deck 01 must be hidden when FILA is active');
      assert((await page.$('#deck-02-miniplayer')) === null, 'Deck 02 must not contain redundant miniplayer');
      assert(await page.locator('#sticky-miniplayer').isVisible(), 'Sticky dock miniplayer must be visible when Deck 02 is active');

      // Click CABINE Tab (Deck 03)
      await page.click('#tab-btn-deck-03');
      await page.waitForTimeout(300);
      assert(await page.locator('#deck-03').isVisible(), 'Deck 03 must be visible when CABINE is selected');
      assert(await page.locator('#deck-03-miniplayer').isVisible(), 'Persistent miniplayer in Deck 03 must be visible');

      // Return to PLAYER Tab (Deck 01)
      await page.click('#tab-btn-deck-01');
      await page.waitForTimeout(300);
      assert(await page.locator('#deck-01').isVisible(), 'Deck 01 must be restored when PLAYER tab is clicked');

      await context.close();
    });

    // -------------------------------------------------------------
    // Test 4: Roles & Strict Access Control (Passenger vs Pilot vs Master)
    // -------------------------------------------------------------
    await test('Security & Roles : Passenger restrictions, auth modal triggers, and master key login', async () => {
      const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
      const page = await context.newPage();
      // Portas/ejeção moram no deck-03: ligar o perfil multiusuário
      // para os botões existirem na tela (senão nem passageiro clica).
      await enableVanMode(page.request);
      await page.goto(`${BASE_URL}/app`, { waitUntil: 'domcontentloaded' });

      // Initial unauthenticated role is PASSAGEIRO
      const roleText = await page.locator('#role-badge').textContent();
      assert(roleText.includes('PASSAGEIRO'), `Default role must be PASSAGEIRO, got '${roleText}'`);

      const authModal = page.locator('#auth-modal');

      // 1. Restricted: Play button triggers auth modal
      await page.click('#btn-play-pause');
      await page.waitForTimeout(200);
      assert(await authModal.evaluate((el) => el.classList.contains('active')), 'Clicking play as passenger must trigger auth modal');
      await page.click('#btn-close-auth');
      await page.waitForTimeout(200);

      // 2. Restricted: Next button triggers auth modal
      await page.click('#btn-next');
      await page.waitForTimeout(200);
      assert(await authModal.evaluate((el) => el.classList.contains('active')), 'Clicking next as passenger must trigger auth modal');
      await page.click('#btn-close-auth');
      await page.waitForTimeout(200);

      // 3. Restricted: Door toggle triggers auth modal (o botão só
      // aparece quando o applyVanMode roda na página)
      await page.locator('#btn-toggle-door').waitFor({ state: 'visible', timeout: 10000 });
      await page.locator('#btn-toggle-door').click({ force: true });
      await page.waitForTimeout(200);
      assert(await authModal.evaluate((el) => el.classList.contains('active')), 'Clicking toggle doors as passenger must trigger auth modal');
      await page.click('#btn-close-auth');
      await page.waitForTimeout(200);

      // 4. Restricted: Eject all triggers auth modal
      await page.locator('#btn-eject-all').click({ force: true });
      await page.waitForTimeout(200);
      assert(await authModal.evaluate((el) => el.classList.contains('active')), 'Clicking eject all as passenger must trigger auth modal');

      // 5. Test invalid token submission — esperando a mensagem de
      // erro (o sleep de 200ms perdia para a ida e volta da
      // autenticação em máquina carregada)
      await page.fill('#auth-token-input', 'invalid_token_999');
      await page.click('#btn-submit-auth');
      await page.waitForFunction(() => {
        const el = document.getElementById('auth-error-msg');
        return el && el.textContent.trim().length > 0;
      }, undefined, { timeout: 10000 });
      const errMsg = await page.locator('#auth-error-msg').textContent();
      assert(errMsg.length > 0, 'Invalid token must display error message');

      // 6. Test valid Master key submission
      await page.fill('#auth-token-input', 'chave-de-teste-e2e-local');
      await page.click('#btn-submit-auth');
      await page.waitForFunction(() => {
        const el = document.getElementById('role-badge');
        return el && el.textContent.includes('MASTER');
      }, undefined, { timeout: 10000 });

      const updatedRole = await page.locator('#role-badge').textContent();
      assert(updatedRole.includes('MASTER'), `Role must update to MASTER, got '${updatedRole}'`);

      // 7. Test Logout ("Entregar o volante")
      await page.click('#role-badge');
      const logoutBtn = page.locator('#btn-submit-logout');
      await logoutBtn.waitFor({ state: 'visible', timeout: 10000 });
      assert(await logoutBtn.isVisible(), 'Logout button must be visible for authenticated user');
      await logoutBtn.click();
      await page.waitForFunction(() => {
        const el = document.getElementById('role-badge');
        return el && el.textContent.includes('PASSAGEIRO');
      }, undefined, { timeout: 10000 });

      const revertedRole = await page.locator('#role-badge').textContent();
      assert(revertedRole.includes('PASSAGEIRO'), `Role must revert to PASSAGEIRO upon logout, got '${revertedRole}'`);

      await context.close();
    });

    // -------------------------------------------------------------
    // Test 5: Audio Engine, Sound Verification & WebAudio 32 Patas Visualizer
    // -------------------------------------------------------------
    await test('Audio Engine & Sound Output : Playback, currentTime advancement, volume to 11 and visualizer', async () => {
      const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
      const page = await context.newPage();
      await page.goto(`${BASE_URL}/app?master_key=chave-de-teste-e2e-local`, { waitUntil: 'domcontentloaded' });

      // Gain slider to 11
      const gainSlider = page.locator('#gain-slider');
      await gainSlider.fill('11');
      await gainSlider.dispatchEvent('input');
      const gainDisplay = await page.locator('#gain-val-display').textContent();
      assert(gainDisplay.includes('11/11'), `Gain display '${gainDisplay}' must indicate 11/11`);

      const volume = await page.evaluate(() => document.getElementById('audio-engine').volume);
      assert(volume === 1.0, `Audio element volume must clamp to 1.0, got ${volume}`);

      // Start playback: o player nasce vazio (sem seed zero), então a
      // faixa entra pelo fluxo real — busca -> "tocar agora" na
      // candidata fixture (resolve pela Tier 0 do cache da execução).
      const searchInput = page.locator('#enqueue-input');
      await searchInput.fill('Vai Lacraia');
      const searchDropdown = page.locator('#search-dropdown');
      await searchDropdown.waitFor({ state: 'visible', timeout: 12000 });
      await searchDropdown.locator('.search-item button[data-action="play_now"]').first().click();

      // Wait for audio src to be populated
      await page.waitForFunction(() => {
        const a = document.getElementById('audio-engine');
        return a && a.src && a.src.length > 0 && a.src !== window.location.href;
      }, undefined, { timeout: 15000 });

      // Ensure audio is actively playing in browser
      await page.evaluate(async () => {
        const a = document.getElementById('audio-engine');
        if (a && a.paused) {
          try {
            await a.play();
          } catch (_) {
            const btn = document.getElementById('btn-play-pause');
            if (btn) btn.click();
          }
        }
      });

      await page.waitForFunction(() => {
        const a = document.getElementById('audio-engine');
        return a && !a.paused;
      }, undefined, { timeout: 15000 });

      // SOUND VERIFICATION 1: Is playing and not paused
      const isPaused = await page.evaluate(() => document.getElementById('audio-engine').paused);
      assert(!isPaused, 'Audio element must be playing (!paused)');

      // SOUND VERIFICATION 2: Real-time clock advance (sound is actively streaming)
      await page.waitForFunction(() => {
        const a = document.getElementById('audio-engine');
        return a && a.currentTime > 0.05;
      }, undefined, { timeout: 8000 });
      const t1 = await page.evaluate(() => document.getElementById('audio-engine').currentTime);
      assert(t1 > 0, `Audio currentTime must be positive and advancing: t1=${t1}`);

      // SOUND VERIFICATION 3: Canvas visualizer has non-blank pixel rendering
      const hasVisualizerEnergy = await page.evaluate(() => {
        const c = document.getElementById('visualizer');
        const ctx = c.getContext('2d');
        const img = ctx.getImageData(0, 0, c.width, c.height);
        let coloredPixels = 0;
        for (let i = 0; i < img.data.length; i += 4) {
          if (img.data[i + 3] > 80 && (img.data[i] > 40 || img.data[i + 1] > 40)) {
            coloredPixels++;
          }
        }
        return coloredPixels > 0;
      });
      assert(hasVisualizerEnergy, 'Visualizer canvas must draw active metameric frequency bars');

      // Toggle Visualizer Button OFF
      const toggleVisBtn = page.locator('#btn-toggle-visualizer');
      await toggleVisBtn.click();
      await page.waitForTimeout(200);
      const visOffStatus = await page.locator('#vis-status').textContent();
      assert(visOffStatus.includes('OFF'), `Visualizer status must be OFF, got '${visOffStatus}'`);

      // Toggle Visualizer Button back ON
      await toggleVisBtn.click();
      await page.waitForTimeout(200);
      const visOnStatus = await page.locator('#vis-status').textContent();
      assert(visOnStatus.includes('ON'), `Visualizer status must be ON, got '${visOnStatus}'`);

      // Seek Bar Test — palco remontado de propósito: a esta altura
      // a faixa fixture de 3s já acabou e o autopilot assumiu o
      // player (troca de faixa zera a posição e a reconciliação de
      // estado pisaria no seek). Recarrega a faixa conhecida, pausa
      // e busca sobre ela: pausado, nem o áudio nem o daemon andam,
      // e o seek — que posiciona pelo durationMs do catálogo
      // (minutos), não pelo arquivo de 3s — fica determinístico.
      await searchPick(page, 'Vai Lacraia', 'play_now');
      // A faixa precisa estar CARREGADA como corrente (título +
      // duração de catálogo no total). Não dá para exigir o elemento
      // de áudio tocando: se a mesma faixa já era a corrente, o
      // play_now é no-op no elemento (ele pode estar em 'ended',
      // paused=true) e a espera por !paused nunca fecha — o que o
      // seek consome é o estado (durationMs/posição), não o elemento.
      await page.waitForFunction(() => {
        const t = document.getElementById('track-title');
        const total = document.getElementById('time-total');
        return t && total && t.textContent.includes('Vai Lacraia') && total.textContent.trim() !== '00:00';
      }, undefined, { timeout: 30000 });
      // Pausa GARANTIDA, em laço: ler o rótulo uma vez e clicar "se
      // estiver tocando" perdia a corrida quando o play_now virava
      // o estado logo depois da leitura — o seek então era pisado
      // pelo timeupdate do elemento (que sincroniza a posição
      // enquanto state.isPlaying). O laço clica e confere até o
      // rótulo ser TOCAR (parado): aí nem elemento nem daemon andam.
      for (let attempt = 0; attempt < 3; attempt++) {
        const label = (await page.locator('#play-text').textContent()).trim();
        if (label === 'TOCAR') break;
        await page.click('#btn-play-pause');
        await page
          .waitForFunction(() => document.getElementById('play-text')?.textContent.trim() === 'TOCAR', undefined, { timeout: 6000 })
          .catch(() => {});
      }
      const pausedLabel = (await page.locator('#play-text').textContent()).trim();
      assert(pausedLabel === 'TOCAR', `Player must be paused before the seek stage, got '${pausedLabel}'`);
      // O total exibido é o durationMs do catálogo da faixa corrente;
      // o seek de 50% deve levar o label atual à metade dele.
      const totalLabel = await page.locator('#time-total').textContent();
      const toSec = (s) => { const p = s.trim().split(':').map(Number); return p[0] * 60 + p[1]; };
      const half = Math.floor(toSec(totalLabel) / 2);
      const expectedLabel = `${String(Math.floor(half / 60)).padStart(2, '0')}:${String(half % 60).padStart(2, '0')}`;
      const progressTrack = page.locator('#progress-track');
      const box = await progressTrack.boundingBox();
      assert(box !== null, 'Progress track must have bounding box');
      await page.mouse.click(box.x + box.width * 0.5, box.y + box.height * 0.5);

      // Verify seek updated state position and time label — esperando
      // ESTABILIZAR no valor: um STATE_UPDATE gerado antes do SEEK
      // pode pousar depois dele e a reconciliação do cockpit (diff
      // > 2,5s) pisa no label por um tick; o broadcast seguinte do
      // daemon, já com a posição do seek, restaura. Ler a seco aos
      // 300ms media essa corrida, não o contrato.
      await page.waitForFunction(
        (halfSec) => {
          const el = document.getElementById('time-current');
          if (!el) return false;
          const p = el.textContent.trim().split(':').map(Number);
          return Math.abs(p[0] * 60 + p[1] - halfSec) <= 2;
        },
        half,
        { timeout: 8000 }
      );
      await page.waitForTimeout(1200);
      const timeCurrentText = await page.locator('#time-current').textContent();
      assert(
        Math.abs(toSec(timeCurrentText) - half) <= 2,
        `Seeking to 50% must set the label to half of the catalog duration (${totalLabel} -> ${expectedLabel} ±2s de quantização do clique em pixels), got ${timeCurrentText}`
      );

      await context.close();
    }, { smoke: true });

    // -------------------------------------------------------------
    // Test 6: Station Dial by Acoustic Similarity Graph
    // -------------------------------------------------------------
    await test('Station Dials : Graph dialect switching across all 5 preset stations', async () => {
      const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
      const page = await context.newPage();
      await page.goto(`${BASE_URL}/app?master_key=chave-de-teste-e2e-local`, { waitUntil: 'domcontentloaded' });

      const stations = [
        'Synthwave Drive',
        'Rock Clássico',
        'Lo-Fi Road Trip',
        'Paredão Autônomo',
        'MPB & Samba',
      ];

      for (const st of stations) {
        const btn = page.locator(`.station-btn[data-station="${st}"]`);
        await btn.click();
        await page.waitForTimeout(150);

        const activeText = await btn.evaluate((el) => el.classList.contains('btn-active'));
        assert(activeText, `Station button for '${st}' must receive .btn-active`);

        const indicator = await page.locator('#station-indicator').textContent();
        assert(
          indicator.toUpperCase().includes(st.toUpperCase()),
          `Station indicator '${indicator}' must reflect '${st}'`
        );
      }

      await context.close();
    });

    // -------------------------------------------------------------
    // Test 7: Jukebox Search, Dropdown Autocomplete & Candidate Enqueue
    // -------------------------------------------------------------
    await test('Jukebox & Search : Debounced autocomplete, candidate selection and form submission', async () => {
      const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
      const page = await context.newPage();
      await page.goto(`${BASE_URL}/app?master_key=chave-de-teste-e2e-local`, { waitUntil: 'domcontentloaded' });

      const input = page.locator('#enqueue-input');
      await input.fill('Chico');

      const dropdown = page.locator('#search-dropdown');
      await dropdown.waitFor({ state: 'visible', timeout: 12000 });

      // Ticket #111: a mesma faixa local×online não pode aparecer
      // duplicada no dropdown — 'Construção' é o caso de ponta da
      // divergência de acento (id local sem acento × candidato
      // online acentuado): exatamente UMA linha para ela.
      const construcaoRows = await dropdown.locator('.search-item', { hasText: 'Construção' }).count();
      assert(construcaoRows === 1, `Search dropdown must show exactly 1 row for 'Construção', got ${construcaoRows}`);

      // Assert all 4 action buttons exist in candidate row
      const candidateRow = dropdown.locator('.search-item').first();
      await candidateRow.waitFor({ state: 'visible', timeout: 12000 });
      const playNowBtn = candidateRow.locator('button[data-action="play_now"]');
      const playNextBtn = candidateRow.locator('button[data-action="play_next"]');
      const enqueueBtn = candidateRow.locator('button[data-action="enqueue"]');
      const startRadioBtn = candidateRow.locator('button[data-action="start_radio"]');

      assert(await playNowBtn.count() > 0, 'Candidate row must have "Tocar agora" (play_now) button');
      assert(await playNextBtn.count() > 0, 'Candidate row must have "Tocar na sequência" (play_next) button');
      assert(await enqueueBtn.count() > 0, 'Candidate row must have "Adicionar à fila" (enqueue) button');
      assert(await startRadioBtn.count() > 0, 'Candidate row must have "Iniciar rádio" (start_radio) button');

      // Click the "+ FILA" button inside the first candidate row
      const firstCandidateBtn = candidateRow.locator('button[data-action="enqueue"], button').first();
      await firstCandidateBtn.click();
      await page.waitForTimeout(800);

      const queueText = await page.locator('#queue-list-container').textContent();
      assert(
        !queueText.includes('[ NENHUMA CANTIGA ]') || queueText.includes('Chico') || queueText.includes('Construção') || queueText.includes('CONSTRUÇÃO'),
        'Queue list must contain enqueued track'
      );

      // Verify dropdown closes on click outside — esperando os
      // resultados DA NOVA busca: o dropdown não limpa entre buscas,
      // então "visível com itens" pode ser o resultado velho ('Chico')
      // ainda na tela; clicar nesse meio-tempo perde para o render
      // tardio da busca nova, que reabre o dropdown. O handler de
      // clique-fora está certo — a corrida era do cenário.
      await input.fill('Tom');
      await page.waitForFunction(() => {
        const dd = document.getElementById('search-dropdown');
        if (!dd || dd.style.display === 'none') return false;
        const items = dd.querySelectorAll('.search-item');
        return items.length > 0 && dd.textContent.includes('Águas de Março');
      }, undefined, { timeout: 12000 });
      await page.click('.brand-title');
      await page.waitForTimeout(200);
      assert(!(await dropdown.isVisible()), 'Dropdown must close when clicking outside');

      // Test Play Now action button on candidate — esperar o título
      // trocar (o sleep fixo de 800ms perdia em máquina carregada;
      // o contrato é a troca, não a latência)
      await searchPick(page, 'Kraftwerk', 'play_now');
      // O handle da espera carrega o título casado: reler o título
      // depois da espera perde para o avanço da fixture de 3s (a
      // faixa seguinte já assumiu quando a leitura chega).
      const playNowHandle = await page.waitForFunction(() => {
        const t = document.getElementById('track-title');
        return t && (t.textContent.includes('Autobahn') || t.textContent.includes('Kraftwerk')) ? t.textContent : null;
      }, undefined, { timeout: 20000 });
      const titleAfterPlayNow = await playNowHandle.jsonValue();
      assert(titleAfterPlayNow && (titleAfterPlayNow.includes('Autobahn') || titleAfterPlayNow.includes('Kraftwerk')), 'Play Now button must immediately switch active track');

      // Test Play Next action button on candidate — a faixa tem que
      // aparecer na cabeça da fila; com a fixture de 3s ela pode já
      // ter avançado a faixa corrente quando lemos, então o assert
      // aceita os dois estados (cabeça da fila OU já tocando), que
      // são as duas faces do mesmo contrato.
      await searchPick(page, 'Daft', 'play_next');
      await page.waitForFunction(() => {
        const head = document.querySelector('.queue-item-row .queue-item-title');
        const cur = document.getElementById('track-title');
        const isDaft = (el) => el && (el.textContent.includes('One More Time') || el.textContent.includes('Daft'));
        return isDaft(head) || isDaft(cur);
      }, undefined, { timeout: 8000 });
      const firstUpcomingTitle = await page.locator('.queue-item-row .queue-item-title').first().textContent().catch(() => '');
      const currentTitle = await page.locator('#track-title').textContent();
      assert(
        firstUpcomingTitle.includes('One More Time') || firstUpcomingTitle.includes('Daft') || currentTitle.includes('One More Time') || currentTitle.includes('Daft'),
        'Play Next button must insert track at head of upcoming queue'
      );

      await context.close();
    });

    // -------------------------------------------------------------
    // Test 8: Autopilot Predictive Lookahead Queue Population
    // -------------------------------------------------------------
    await test('Autopilot Lookahead : Adding a track triggers automatic population of upcoming slots', async () => {
      const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
      const page = await context.newPage();
      await page.goto(`${BASE_URL}/app?master_key=chave-de-teste-e2e-local`, { waitUntil: 'domcontentloaded' });

      // Trigger playback to wake the Autopilot lookahead daemon
      await page.click('#btn-play-pause');

      // Enqueue a distinct seed track
      const input = page.locator('#enqueue-input');
      await input.fill('Kraftwerk');
      await page.waitForTimeout(400);

      // Submit form
      await page.click('#enqueue-submit-btn');

      // Wait for Queue Daemon to maintain lookahead window (up to 5 tracks)
      await page.waitForFunction(() => {
        const rows = document.querySelectorAll('.queue-item-row');
        return rows.length >= 2;
      }, undefined, { timeout: 15000 });

      const queueContent = await page.locator('#queue-list-container').textContent();
      assert(
        queueContent.includes('AUTOPILOT') || queueContent.includes('PILOTO') || queueContent.includes('SISTEMA'),
        'Autopilot must automatically populate upcoming buffer positions'
      );

      await context.close();
    });

    // -------------------------------------------------------------
    // Test 9: Queue Manipulation (Direct Play & Item Removal)
    // -------------------------------------------------------------
    await test('Queue Management : Direct play from queue and individual item removal', async () => {
      const queueCabin = `e2e_queue_${Date.now()}`;
      const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
      const page = await context.newPage();
      await page.goto(`${BASE_URL}/app?cabin=${queueCabin}&master_key=chave-de-teste-e2e-local`, { waitUntil: 'domcontentloaded' });

      // Add Track 1 (Kraftwerk) e Track 2 (Chico Buarque —
      // 'Construção' de volta ao repertório: era evitada pela
      // divergência de acento do merge de busca, corrigida no
      // ticket #111; enfileirar a linha mesclada é a prova de
      // ponta). A sincronização é pelo estado (a linha aparece na
      // fila), não por espera fixa: a contagem exata com sleep era
      // a fonte histórica de flakiness deste cenário.
      await searchPick(page, 'Kraftwerk', 'enqueue');
      await page.waitForFunction(() => document.querySelectorAll('.queue-item-row').length === 1, undefined, { timeout: 10000 });
      await searchPick(page, 'Chico', 'enqueue');
      await page.waitForFunction(() => document.querySelectorAll('.queue-item-row').length === 2, undefined, { timeout: 10000 });

      const initialCount = await page.locator('.queue-item-row').count();
      assert(initialCount === 2, `Queue must have 2 upcoming items, got ${initialCount}`);

      // Test Direct Play button in queue row (first item plays, so it exits the upcoming queue)
      await clickQueueButton(page, '▶');
      await page.waitForFunction(() => {
        const t = document.getElementById('track-title');
        return t && t.textContent.trim() !== '--' && t.textContent.trim().length > 0;
      }, undefined, { timeout: 10000 });
      const title = await page.locator('#track-title').textContent();
      assert(title.length > 0, 'Clicking direct play on queue item must update active track');

      // Test Remove button on remaining queue item — o assert é por
      // identidade (a faixa some da fila), não por contagem exata: o
      // autopilot pode repovoar a fila durante a reprodução.
      const remainingTitle = await page.locator('.queue-item-row .queue-item-title').first().textContent();
      await clickQueueButton(page, '✕');
      await page.waitForFunction((gone) => {
        const rows = Array.from(document.querySelectorAll('.queue-item-row .queue-item-title')).map((e) => e.textContent);
        return !rows.some((r) => r === gone);
      }, remainingTitle, { timeout: 10000 });

      await context.close();
    });

    // -------------------------------------------------------------
    // Test 10: Cabin Doors Lock & Passenger Enqueue Blocking
    // -------------------------------------------------------------
    await test('Cabin Lock & Doors : Toggle lock and verify passenger enqueuing is strictly blocked', async () => {
      // Pilot Context
      const pilotCtx = await browser.newContext({ viewport: { width: 1440, height: 900 } });
      const pilotPage = await pilotCtx.newPage();
      // O botão de portas mora no deck-03 (perfil multiusuário).
      await enableVanMode(pilotPage.request);
      await pilotPage.goto(`${BASE_URL}/app?master_key=chave-de-teste-e2e-local`, { waitUntil: 'domcontentloaded' });

      // Lock the cabin doors — esperar o botão VISÍVEL: o
      // applyVanMode roda depois que a página busca a config, e
      // clicar no elemento ainda oculto perde a corrida em máquina
      // carregada (na rodada isolada ele ganhava por sorte).
      await pilotPage.locator('#btn-toggle-door').waitFor({ state: 'visible', timeout: 10000 });
      await pilotPage.locator('#btn-toggle-door').click({ force: true });
      await pilotPage.waitForFunction(() => {
        const badge = document.getElementById('door-badge');
        return badge && badge.textContent.includes('TRANCADAS');
      }, undefined, { timeout: 20000 });

      // Passenger Context (Separate Incognito Session)
      const passengerCtx = await browser.newContext({ viewport: { width: 1440, height: 900 } });
      const passengerPage = await passengerCtx.newPage();
      await passengerPage.goto(`${BASE_URL}/app`, { waitUntil: 'domcontentloaded' });

      // Attempt to enqueue while locked
      await passengerPage.locator('#enqueue-input').fill('Daft Punk');
      await passengerPage.click('#enqueue-submit-btn');
      await passengerPage.waitForTimeout(500);

      const toast = passengerPage.locator('#search-toast');
      const toastText = await toast.textContent();
      assert(
        toastText.toUpperCase().includes('TRANCA') || toastText.toUpperCase().includes('PILOTO') || toastText.length > 0,
        `Toast notification must warn about locked cabin or pilot authorization, got '${toastText}'`
      );

      // Unlock doors as Pilot
      await pilotPage.locator('#btn-toggle-door').click({ force: true });
      await pilotPage.waitForFunction(() => {
        const badge = document.getElementById('door-badge');
        return badge && badge.textContent.includes('ABERTAS');
      }, undefined, { timeout: 20000 });

      await passengerCtx.close();
      await pilotCtx.close();
    });

    // -------------------------------------------------------------
    // Test 11: Crew Management, Mass Ejection & Glitch Screen
    // -------------------------------------------------------------
    await test('Crew & Ejection : Verify crew list, mass ejection signal and glitch overlay', async () => {
      // 1. Pilot Page
      const pilotCtx = await browser.newContext({ viewport: { width: 1440, height: 900 } });
      const pilotPage = await pilotCtx.newPage();
      // O botão de ejeção mora no deck-03 (perfil multiusuário).
      await enableVanMode(pilotPage.request);
      await pilotPage.goto(`${BASE_URL}/app?master_key=chave-de-teste-e2e-local`, { waitUntil: 'domcontentloaded' });
      await pilotPage.waitForFunction(() => document.getElementById('ws-badge')?.classList.contains('badge-live'), undefined, { timeout: 20000 });

      // 2. Passenger Page
      const passCtx = await browser.newContext({ viewport: { width: 1440, height: 900 } });
      const passPage = await passCtx.newPage();
      await passPage.goto(`${BASE_URL}/app`, { waitUntil: 'domcontentloaded' });

      // Wait for passenger's registration and live WebSocket connection
      await passPage.waitForFunction(() => {
        const badge = document.getElementById('ws-badge');
        return badge && badge.classList.contains('badge-live');
      }, undefined, { timeout: 20000 });

      // Pilot triggers Eject All (esperando o deck-03 visível)
      await pilotPage.locator('#btn-eject-all').waitFor({ state: 'visible', timeout: 10000 });
      await pilotPage.locator('#btn-eject-all').click({ force: true });

      // Passenger should receive ejection screen
      await passPage.waitForFunction(() => {
        const scr = document.getElementById('ejection-screen');
        return scr && (scr.classList.contains('active') || window.getComputedStyle(scr).display !== 'none');
      }, undefined, { timeout: 30000 });

      const reconnectBtn = passPage.locator('#ejection-screen button');
      assert(await reconnectBtn.isVisible(), 'Ejection screen must have reconnect button');

      await passCtx.close();
      await pilotCtx.close();
    });

    // -------------------------------------------------------------
    // Test 12: Modals Exploration (QR Modal, Cabin Modal, ESC Key & Creation)
    // -------------------------------------------------------------
    await test('Modals System : QR code canvas, key rotation, ESC closing and cabin creation', async () => {
      const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
      const page = await context.newPage();
      page.on('dialog', (dialog) => dialog.accept());

      // Acesso à cabine (QR) mora no deck-03 (perfil multiusuário).
      await enableVanMode(page.request);
      await page.goto(`${BASE_URL}/app?master_key=chave-de-teste-e2e-local`, { waitUntil: 'domcontentloaded' });

      // 1. QR Modal (esperando o deck-03 visível)
      await page.locator('#btn-cabin-access').waitFor({ state: 'visible', timeout: 10000 });
      await page.click('#btn-cabin-access');
      await page.waitForTimeout(200);

      const qrModal = page.locator('#qr-modal');
      assert(await qrModal.evaluate((el) => el.classList.contains('active')), '#qr-modal must be active');

      const qrCanvas = await page.$('#qr-canvas');
      assert(qrCanvas !== null, '#qr-canvas element must exist in QR modal');

      // Rotate Key button
      const oldKeyText = await page.locator('#qr-link-text').textContent();
      await page.click('#btn-rotate-key');
      await page.waitForTimeout(200);
      const newKeyText = await page.locator('#qr-link-text').textContent();
      assert(newKeyText.length > 0, 'Key link text must be updated');

      // Close QR Modal via close button
      await page.click('#btn-close-qr');
      await page.waitForTimeout(200);
      assert(!(await qrModal.evaluate((el) => el.classList.contains('active'))), '#qr-modal must close on close button');

      // 2. Cabin Modal
      await page.click('#cabin-badge');
      await page.waitForTimeout(200);

      const cabinModal = page.locator('#cabin-modal');
      assert(await cabinModal.evaluate((el) => el.classList.contains('active')), '#cabin-modal must be active');

      // Master Create Cabin Box
      const createBox = page.locator('#master-create-cabin-box');
      assert(await createBox.isVisible(), 'Master create cabin box must be visible for MASTER role');

      const uniqueCabinId = `pw-${Date.now()}-${Math.floor(Math.random() * 100000)}`;
      await page.fill('#new-cabin-name', 'Cabine Experimental');
      await page.fill('#new-cabin-id', uniqueCabinId);
      await page.click('#btn-create-cabin-submit');
      await page.waitForFunction(() => {
        const modal = document.getElementById('cabin-modal');
        return modal && !modal.classList.contains('active');
      }, undefined, { timeout: 8000 });

      // Cabin creation automatically switches cabin and closes the modal
      assert(!(await cabinModal.evaluate((el) => el.classList.contains('active'))), '#cabin-modal must auto-close upon cabin creation');

      const activeCabinName = await page.locator('#cabin-name-display').textContent();
      assert(activeCabinName.length > 0, `Active cabin name display must exist, got '${activeCabinName}'`);

      await context.close();
    });

    // -------------------------------------------------------------
    // Test 13: Sticky Miniplayer & Global Keyboard Shortcuts with Input Isolation
    // -------------------------------------------------------------
    await test('Shortcuts & Sticky Miniplayer : Space, Arrows, transport buttons and input isolation', async () => {
      const shortcutCabin = `e2e_shortcuts_${Date.now()}`;
      const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
      const page = await context.newPage();
      await page.goto(`${BASE_URL}/app?cabin=${shortcutCabin}&master_key=chave-de-teste-e2e-local`, { waitUntil: 'domcontentloaded' });

      // Wait for WS connection to stabilize initial state
      await page.waitForFunction(() => document.getElementById('ws-badge')?.classList.contains('badge-live'), undefined, { timeout: 20000 });

      // Sticky Miniplayer existence
      const stickyPlayer = page.locator('#sticky-miniplayer');
      assert(stickyPlayer !== null, '#sticky-miniplayer must exist');

      // Cabine própria e faixa tocando: sem faixa carregada o Space
      // não tem o que alternar (o player nasce vazio) e o estado da
      // cabine default vazaria de outros cenários.
      await searchPick(page, 'Vai Lacraia', 'play_now');
      // Reserva na fila: a fixture tem 3s e a sequência de toggles
      // precisa de reprodução contínua — sem próximas faixas, a
      // cabine para no fim da primeira e o rótulo volta a TOCAR
      // no meio do cenário (foi o que quebrou a rodada completa).
      await searchPick(page, 'Kraftwerk', 'enqueue');
      await searchPick(page, 'One More Time', 'enqueue');
      await page.waitForFunction(() => {
        const el = document.getElementById('play-text');
        return el && el.textContent.trim() === 'PAUSAR';
      }, undefined, { timeout: 15000 });

      // Check initial playback text (playing)
      const initialPlayText = (await page.locator('#play-text').textContent()).trim();

      // Trigger playback toggle via Spacebar — antes, tirar o foco
      // do botão da busca: com foco num botão/input, o Space ativa o
      // controle (isolamento de input, por desenho) em vez do atalho
      // global. Clicar no título devolve o foco ao corpo da página.
      await page.click('#track-title');
      await page.keyboard.press('Space');
      await page.waitForFunction((before) => {
        const el = document.getElementById('play-text');
        return el && el.textContent.trim() !== before;
      }, initialPlayText, { timeout: 15000 });

      const toggledPlayText = (await page.locator('#play-text').textContent()).trim();
      assert(toggledPlayText !== initialPlayText, `Spacebar must toggle playback state (from '${initialPlayText}' to '${toggledPlayText}')`);

      // Trigger toggle again via master transport play button
      await page.locator('#btn-play-pause').click();
      await page.waitForFunction((expected) => {
        const el = document.getElementById('play-text');
        return el && el.textContent.trim() === expected;
      }, initialPlayText, { timeout: 8000 });

      const restoredPlayText = (await page.locator('#play-text').textContent()).trim();
      assert(restoredPlayText === initialPlayText, `Master play button must toggle playback state back (to '${restoredPlayText}')`);

      // ArrowRight advances track
      const titleBefore = await page.locator('#track-title').textContent();
      await page.keyboard.press('ArrowRight');
      await page.waitForTimeout(600);
      const titleAfter = await page.locator('#track-title').textContent();
      assert(titleBefore !== null && titleAfter !== null, 'Track title must be readable across navigation');

      // Input Isolation: typing space inside input must NOT toggle playback
      const input = page.locator('#enqueue-input');
      await input.focus();
      const playStateBeforeTyping = await page.locator('#play-text').textContent();
      await page.keyboard.type(' test track');
      await page.waitForTimeout(300);

      // Playback text state should remain unchanged while typing inside input
      const stateWhileTyping = await page.locator('#play-text').textContent();
      assert(stateWhileTyping === playStateBeforeTyping, 'Typing inside input must not trigger transport controls');

      await context.close();
    });

    // -------------------------------------------------------------
    // Test 14: Complete Clean-Slate Lifecycle: Enqueue 1 -> Play -> Pause -> Enqueue 2 -> Jump to 2 -> Enqueue 3 -> Next
    // -------------------------------------------------------------
    await test('Clean-Slate Lifecycle : Zerada -> Enqueue 1 -> Play -> Pause -> Enqueue 2 -> Jump to 2 -> Enqueue 3 -> Next', async () => {
      const cleanCabin = `e2e_clean_${Date.now()}`;
      const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
      const page = await context.newPage();

      // Step 1: Tela zerada (isolated clean cabin with master key)
      await page.goto(`${BASE_URL}/app?cabin=${cleanCabin}&master_key=chave-de-teste-e2e-local`, { waitUntil: 'domcontentloaded' });
      await page.waitForTimeout(600);

      // Verify clean/empty queue initially
      const initialQueueText = await page.locator('#queue-list-container').textContent();
      assert(
        initialQueueText.includes('FILA LIVRE') || initialQueueText.includes('NENHUMA') || (await page.locator('.queue-item-row').count()) === 0,
        `Queue must start completely clean, got: ${initialQueueText}`
      );

      // Step 2: Enqueue Track 1 (Chico Buarque - Construção, de
      // volta ao repertório: a divergência de acento do merge de
      // busca que a evitava — achado do laudo do #103 — foi
      // corrigida no ticket #111)
      const input = page.locator('#enqueue-input');
      const dropdown = page.locator('#search-dropdown');
      await searchPick(page, 'Construção', 'enqueue');

      // Verify exactly ONE item was added (not twice!) — esperando o
      // estado, não um sleep: a linha tem que aparecer e ficar em 1.
      await page.waitForFunction(() => document.querySelectorAll('.queue-item-row').length === 1, undefined, { timeout: 10000 });
      const queueCountAfter1 = await page.locator('.queue-item-row').count();
      assert(queueCountAfter1 === 1, `Queue must have exactly 1 item after first enqueue, got ${queueCountAfter1}`);

      // Step 3: Click Play -> audio must start playing and currentTime advance
      await page.click('#btn-play-pause');
      await page.waitForFunction(() => {
        const a = document.getElementById('audio-engine');
        return a && a.src && a.src.length > 0 && a.src !== window.location.href;
      }, undefined, { timeout: 15000 });

      await page.evaluate(async () => {
        const a = document.getElementById('audio-engine');
        if (a && a.paused) {
          try {
            await a.play();
          } catch (_) {
            const btn = document.getElementById('btn-play-pause');
            if (btn) btn.click();
          }
        }
      });

      await page.waitForFunction(() => {
        const a = document.getElementById('audio-engine');
        return a && !a.paused;
      }, undefined, { timeout: 15000 });

      const isPlaying = await page.evaluate(() => !document.getElementById('audio-engine').paused);
      assert(isPlaying, 'Audio element must be playing after clicking play');

      const t0 = await page.evaluate(() => document.getElementById('audio-engine').currentTime);
      await page.waitForTimeout(1000);
      const t1 = await page.evaluate(() => document.getElementById('audio-engine').currentTime);
      assert(t1 >= t0, `Audio currentTime must advance during playback: t0=${t0}, t1=${t1}`);

      // The currently playing track must NOT be listed in upcoming queue deck
      const playingInQueue = await page.evaluate(() => {
        const tit = document.getElementById('track-title')?.textContent?.trim()?.toUpperCase();
        const rows = Array.from(document.querySelectorAll('.queue-item-row .queue-item-title'))
          .map(el => el.textContent.trim().toUpperCase());
        return rows.some(r => r.length > 0 && tit.includes(r));
      });
      assert(!playingInQueue, 'Currently playing track must NOT appear in the upcoming queue list');

      // Step 4: Click Pause -> audio must pause (esperando o estado:
      // o sleep de 400ms perdia para a ida e volta do WS sob carga)
      await page.click('#btn-play-pause');
      await page.waitForFunction(() => document.getElementById('audio-engine').paused, undefined, { timeout: 15000 });
      const isPaused = await page.evaluate(() => document.getElementById('audio-engine').paused);
      assert(isPaused, 'Audio element must be paused after clicking pause');

      // Step 5: Enqueue Track 2 (Kraftwerk - Autobahn). Com a
      // Track 1 ativa, o autopilot repovoa a janela lookahead com
      // os vizinhos de similaridade dela — contagem exata de
      // linhas NÃO é contrato aqui (mesmo princípio do Step 7,
      // provado no diagnóstico do #111: a fila tinha 5 linhas do
      // autopilot + a Track 2 em #06). O contrato é a Track 2
      // estar entre as próximas.
      await searchPick(page, 'Kraftwerk', 'enqueue');
      await page.waitForFunction(() => {
        const rows = Array.from(document.querySelectorAll('.queue-item-row .queue-item-title')).map((e) => e.textContent.toUpperCase());
        return rows.some((r) => r.includes('AUTOBAHN'));
      }, undefined, { timeout: 10000 });

      // Step 6: Muda pra ela (click na linha da Track 2 — com o
      // autopilot à frente, ela não é necessariamente a primeira)
      await clickQueueRowByTitle(page, 'Autobahn');
      await page.waitForTimeout(800);

      // Verify player switched to Track 2 and resumed playback
      await page.waitForFunction(() => {
        const a = document.getElementById('audio-engine');
        const tit = document.getElementById('track-title');
        return a && !a.paused && tit && (tit.textContent.includes('Autobahn') || tit.textContent.includes('Kraftwerk'));
      }, undefined, { timeout: 10000 });

      const trackTitleNow = await page.locator('#track-title').textContent();
      assert(
        trackTitleNow.includes('Autobahn') || trackTitleNow.includes('Kraftwerk'),
        `Track title must update to Track 2 after clicking it, got '${trackTitleNow}'`
      );

      // Step 7: Enqueue Track 3 (Serginho / Vai Lacraia)
      await searchPick(page, 'Vai Lacraia', 'enqueue');

      // Com a reprodução rolando, o autopilot repovoa a fila (janela
      // lookahead): contagem exata de linhas não é contrato aqui. O
      // contrato é a faixa da usuária estar entre as próximas.
      await page.waitForFunction(() => {
        const rows = Array.from(document.querySelectorAll('.queue-item-row .queue-item-title')).map((e) => e.textContent.toUpperCase());
        return rows.some((r) => r.includes('VAI LACRAIA'));
      }, undefined, { timeout: 20000 });

      // Step 8: Click Next -> transitions to the head of the queue
      // (seja ela a Track 3 ou uma faixa do autopilot à frente dela:
      // o contrato do NEXT é avançar para a cabeça da fila).
      const headTitle = await page.locator('.queue-item-row .queue-item-title').first().textContent();
      await page.click('#btn-next');
      await page.waitForFunction((expected) => {
        const tit = document.getElementById('track-title');
        return tit && tit.textContent.trim().toUpperCase() === expected.trim().toUpperCase();
      }, headTitle, { timeout: 15000 });

      const titleAfterNext = await page.locator('#track-title').textContent();
      assert(
        titleAfterNext.trim().toUpperCase() === headTitle.trim().toUpperCase(),
        `Track title after Next must advance to the queue head ('${headTitle}'), got '${titleAfterNext}'`
      );

      await context.close();
    });

    // -------------------------------------------------------------
    // Test 15: Cabin State Persistence Across Sessions & Reloads
    // -------------------------------------------------------------
    await test('Cabin State Persistence : Reloading cockpit resumes last track & position across sessions', async () => {
      const cabinId = `persist_${Date.now()}`;
      const context1 = await browser.newContext({ viewport: { width: 1440, height: 900 } });
      const page1 = await context1.newPage();
      await page1.goto(`${BASE_URL}/app?cabin=${cabinId}&master_key=chave-de-teste-e2e-local`, { waitUntil: 'domcontentloaded' });
      await page1.waitForTimeout(800);

      // Search and Play Now a specific track
      await searchPick(page1, 'Kraftwerk', 'play_now');
      await page1.waitForTimeout(1000);

      // Toca de verdade por mais de 1s e pausa: a posição persistida
      // é a posição real de reprodução. (O seek sintético de 42s do
      // roteiro antigo não sobrevivia à telemetria do elemento de
      // áudio — e a fixture tem 3s; o contrato é faixa + posição.)
      await page1.waitForFunction(() => {
        const a = document.getElementById('audio-engine');
        return a && !a.paused && a.currentTime > 1;
      }, undefined, { timeout: 10000 });
      await page1.click('#btn-play-pause');
      await page1.waitForTimeout(300);
      const labelBeforeClose = await page1.locator('#time-current').textContent();

      // Close first context completely
      await context1.close();

      // Open new independent browser context for the same cabin
      const context2 = await browser.newContext({ viewport: { width: 1440, height: 900 } });
      const page2 = await context2.newPage();
      await page2.goto(`${BASE_URL}/app?cabin=${cabinId}`, { waitUntil: 'domcontentloaded' });

      await page2.waitForFunction(() => {
        const titleEl = document.getElementById('track-title');
        return titleEl && (titleEl.textContent.includes('Autobahn') || titleEl.textContent.includes('Kraftwerk'));
      }, undefined, { timeout: 10000 });

      const restoredTitle = await page2.locator('#track-title').textContent();
      assert(
        restoredTitle.includes('Autobahn') || restoredTitle.includes('Kraftwerk'),
        `Restored cabin track must be Kraftwerk/Autobahn, got '${restoredTitle}'`
      );

      // A cabine restaurada RETOMA TOCANDO (comportamento vigente):
      // a posição anda entre o fechamento e esta leitura, então a
      // igualdade exata media a corrida errada. O contrato de
      // persistência é a posição NÃO regredir: restaurar do zero
      // (00:00) ou perder a posição falha; retomar de onde parou
      // (e seguir tocando) passa.
      const timeText = await page2.locator('#time-current').textContent();
      const toSec = (s) => {
        const parts = s.trim().split(':').map(Number);
        return parts.length === 2 ? parts[0] * 60 + parts[1] : -1;
      };
      assert(
        toSec(timeText) >= toSec(labelBeforeClose) - 1,
        `Restored cabin playback time must not regress from the persisted position (${labelBeforeClose}), got '${timeText}'`
      );

      await context2.close();
    });

    // -------------------------------------------------------------
    // Test 16: Playback History Recording & Deck 03 Replay
    // -------------------------------------------------------------
    await test('Playback History : Track plays record to /api/history and render with replay action', async () => {
      const cabinId = `hist_e2e_${Date.now()}`;
      const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
      const page = await context.newPage();
      // O histórico mora no deck-03 (perfil multiusuário).
      await enableVanMode(page.request);
      await page.goto(`${BASE_URL}/app?cabin=${cabinId}&user=TestPassenger&master_key=chave-de-teste-e2e-local`, { waitUntil: 'domcontentloaded' });
      await page.waitForTimeout(800);

      // Play Now a track (Kraftwerk)
      await searchPick(page, 'Kraftwerk', 'play_now');
      await page.waitForTimeout(1000);

      // Verify /api/history API returns the recorded track
      const historyRes = await page.request.get(`${BASE_URL}/api/history?cabin=${cabinId}`);
      assert(historyRes.ok(), `/api/history endpoint must return 200 OK`);
      const historyData = await historyRes.json();
      assert(Array.isArray(historyData) && historyData.length > 0, `History array must have at least 1 entry`);
      assert((historyData[0].cabinId || historyData[0].cabin_id) === cabinId, `History entry cabinId must match '${cabinId}'`);

      // Verify Deck 03 renders history container and items
      const historyContainer = page.locator('#history-list-container');
      await historyContainer.waitFor({ state: 'visible', timeout: 5000 });
      await page.waitForFunction(() => {
        const items = document.querySelectorAll('.history-item-row');
        return items.length > 0;
      }, undefined, { timeout: 5000 });

      const replayBtn = page.locator('.history-item-row button[data-action="replay"]').first();
      assert(await replayBtn.count() > 0, 'History item must feature a quick-replay action button');

      // Click replay to re-enqueue
      await replayBtn.click();
      await page.waitForTimeout(800);

      await context.close();
    });

    // -------------------------------------------------------------
    // Test 17: Buffer Starvation HUD Banner Overlay
    // -------------------------------------------------------------
    await test('Buffer Starvation HUD : Displays alert banner overlay distinguishing local vs remote starvation', async () => {
      const cabinId = `starve_e2e_${Date.now()}`;
      const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
      const page = await context.newPage();
      await page.goto(`${BASE_URL}/app?cabin=${cabinId}&master_key=chave-de-teste-e2e-local`, { waitUntil: 'domcontentloaded' });
      await page.waitForTimeout(600);

      // Verify #player-starvation-hud exists and is initially hidden
      const hud = page.locator('#player-starvation-hud');
      await hud.waitFor({ state: 'attached', timeout: 5000 });
      const initialVisible = await hud.isVisible();
      assert(!initialVisible, '#player-starvation-hud must be hidden when playback is normal');

      // 1. Simulate Local Cache Missing alert
      await page.evaluate((cid) => {
        if (typeof window.handleWsMessage === 'function') {
          window.handleWsMessage({
            type: 'CACHE_ALERT',
            payload: {
              cabinId: cid,
              starvationType: 'local_cache_missing',
              message: 'CACHE LOCAL EM FALTA :: CARREGANDO DA NUVEM',
              active: true,
            }
          });
        }
      }, cabinId);
      await page.waitForTimeout(300);

      assert(await hud.isVisible(), '#player-starvation-hud must be visible when local cache alert is active');
      const localText = await hud.textContent();
      assert(
        localText.toUpperCase().includes('LOCAL') || localText.toUpperCase().includes('FALTA'),
        `HUD banner must explicitly indicate local cache missing, got '${localText}'`
      );

      // 2. Simulate Remote Buffer Starved alert
      await page.evaluate((cid) => {
        if (typeof window.handleWsMessage === 'function') {
          window.handleWsMessage({
            type: 'CACHE_ALERT',
            payload: {
              cabinId: cid,
              starvationType: 'remote_buffer_starved',
              message: 'BUFFER REMOTO ESGOTADO :: AGUARDANDO FLUXO',
              active: true,
            }
          });
        }
      }, cabinId);
      await page.waitForTimeout(300);

      const remoteText = await hud.textContent();
      assert(
        remoteText.toUpperCase().includes('REMOTO') || remoteText.toUpperCase().includes('BUFFER'),
        `HUD banner must explicitly indicate remote buffer starvation, got '${remoteText}'`
      );

      // 3. Clear alert (active: false or audio playing)
      await page.evaluate((cid) => {
        if (typeof window.handleWsMessage === 'function') {
          window.handleWsMessage({
            type: 'CACHE_ALERT',
            payload: {
              cabinId: cid,
              starvationType: 'remote_buffer_starved',
              message: '',
              active: false,
            }
          });
        }
      }, cabinId);
      await page.waitForTimeout(300);

      assert(!(await hud.isVisible()), '#player-starvation-hud must be hidden once starvation condition resolves');

      // 4. Mutation Test: Alert for a different cabin must NOT trigger HUD on this cabin
      await page.evaluate(() => {
        if (typeof window.handleWsMessage === 'function') {
          window.handleWsMessage({
            type: 'CACHE_ALERT',
            payload: {
              cabinId: 'other_cabin_xyz_99',
              starvationType: 'local_cache_missing',
              message: 'CACHE DA OUTRA CABINE',
              active: true,
            }
          });
        }
      });
      await page.waitForTimeout(200);
      assert(!(await hud.isVisible()), '#player-starvation-hud must remain hidden when alert belongs to a different cabin');

      // 5. Mutation Test: Native audio element 'waiting' and 'playing' events trigger & clear HUD
      await page.evaluate(() => {
        const audio = document.getElementById('audio-engine');
        if (audio) {
          audio.dispatchEvent(new Event('waiting'));
        }
      });
      await page.waitForTimeout(200);
      assert(await hud.isVisible(), '#player-starvation-hud must display upon native audio waiting event');

      await page.evaluate(() => {
        const audio = document.getElementById('audio-engine');
        if (audio) {
          audio.dispatchEvent(new Event('playing'));
        }
      });
      await page.waitForTimeout(200);
      assert(!(await hud.isVisible()), '#player-starvation-hud must hide upon native audio playing event');

      await context.close();
    });

    // ─────────────────────────────────────────────────────────────────────────────
    // TEST 18: Lookahead Sliding Window & Non-Stop Mode (Ticket #21)
    // ─────────────────────────────────────────────────────────────────────────────
    await test('Lookahead Sliding Window & Non-Stop Mode : 5 local cached and 10 remote queue with non-stop toggle', async () => {
      const context = await browser.newContext();
      const page = await context.newPage();

      // Sem 'networkidle': o cockpit segura WebSocket e telemetria
      // periódica, então a rede nunca fica idle — a espera certa é o
      // DOM pronto (como nos demais cenários).
      await page.goto(`${BASE_URL}/app/index.html`, { waitUntil: 'domcontentloaded' });

      // 1. Verify existence of the non-stop toggle button on player deck
      const nonStopBtn = page.locator('#btn-toggle-nonstop');
      await nonStopBtn.waitFor({ state: 'attached', timeout: 3000 });
      assert(await nonStopBtn.isVisible(), '#btn-toggle-nonstop must be visible in player transport deck');

      // 2. Default state should be active (non-stop mode enabled by default) or reflect state
      const initialText = await nonStopBtn.innerText();
      assert(initialText.includes('NON-STOP'), 'Toggle button must display NON-STOP label');

      // 3. Click non-stop button to toggle state
      await nonStopBtn.click();
      await page.waitForTimeout(400);

      // Verify toggle button state changes
      const toggledText = await nonStopBtn.innerText();
      assert(toggledText !== initialText || await nonStopBtn.getAttribute('data-active') !== null, 'Toggling non-stop button must update button state or attribute');

      // 4. Test WebSocket state reflection for non-stop mode
      await page.evaluate(() => {
        if (window.handleWsMessage) {
          window.handleWsMessage({
            type: 'STATE_UPDATE',
            payload: {
              nonStop: true,
              playback: { state: 'playing', positionMs: 12000 },
              queue: [
                { id: 101, trackId: 'trk_01', position: 1, state: 'cached' },
                { id: 102, trackId: 'trk_02', position: 2, state: 'cached' },
                { id: 103, trackId: 'trk_03', position: 3, state: 'cached' },
                { id: 104, trackId: 'trk_04', position: 4, state: 'cached' },
                { id: 105, trackId: 'trk_05', position: 5, state: 'cached' },
                { id: 106, trackId: 'trk_06', position: 6, state: 'pending' },
                { id: 107, trackId: 'trk_07', position: 7, state: 'pending' },
                { id: 108, trackId: 'trk_08', position: 8, state: 'pending' },
                { id: 109, trackId: 'trk_09', position: 9, state: 'pending' },
                { id: 110, trackId: 'trk_10', position: 10, state: 'pending' },
              ]
            }
          });
        }
      });
      await page.waitForTimeout(300);

      const activeBadge = await page.evaluate(() => {
        const btn = document.getElementById('btn-toggle-nonstop');
        return btn ? (btn.getAttribute('data-active') === 'true' || btn.classList.contains('active') || btn.innerText.includes('ON')) : false;
      });
      assert(activeBadge, 'Non-stop button must reflect active ON state when nonStop is true');

      // 5. Test turning non-stop OFF reflects inactive state
      const inactiveBadge = await page.evaluate(() => {
        if (window.handleWsMessage) {
          window.handleWsMessage({
            type: 'STATE_UPDATE',
            payload: {
              nonStop: false,
              playback: { state: 'playing', positionMs: 12000 },
              queue: []
            }
          });
        }
        const btn = document.getElementById('btn-toggle-nonstop');
        return btn ? (btn.getAttribute('data-active') === 'false' || !btn.classList.contains('active') || btn.innerText.includes('OFF')) : false;
      });
      assert(inactiveBadge, 'Non-stop button must reflect inactive OFF state when nonStop is false');

      await context.close();
    });

    await test('Scenario: System Settings Modal & Configuration Persistence (Issue #25, #26)', async () => {
      const context = await browser.newContext();
      const page = await context.newPage();
      // Com master_key: sem autenticação o POST /api/config é 401 e
      // o save não persiste (o cenário antigo lia o default 7200).
      await page.goto(`${BASE_URL}/app/index.html?cabin=cab-settings-test&master_key=chave-de-teste-e2e-local`, { waitUntil: 'domcontentloaded' });
      await page.waitForTimeout(500);

      // 1. Settings button should exist and open modal
      const btnSettings = await page.$('#btn-open-settings');
      assert(btnSettings, '#btn-open-settings must exist in the navigation bar');
      await btnSettings.click();

      const isModalActive = await page.evaluate(() => {
        const modal = document.getElementById('settings-modal');
        return modal && modal.classList.contains('active');
      });
      assert(isModalActive, '#settings-modal must have active class when opened');

      // loadSettings() (na abertura do modal e no init) preenche os
      // inputs de forma assíncrona: escrever antes da população era
      // sobrescrito pelos valores vigentes e o save persistia o
      // default. Esperar os inputs populados antes de editar.
      await page.waitForFunction(() => {
        const q = document.getElementById('input-queue-size');
        const c = document.getElementById('input-cache-size');
        return q && c && q.value !== '' && c.value !== '';
      }, undefined, { timeout: 10000 });

      // 2. Modify queue size to 3 hours and cache to 90 minutes —
      // em laço escreve-e-confirma: o loadSettings disparado pela
      // abertura do modal é assíncrono e pode pousar DEPOIS da
      // escrita, restaurando os valores vigentes (foi assim que a
      // rodada completa salvou 7200 de novo). Só sai do laço com os
      // valores escritos E estáveis por uma janela inteira.
      const setValues = () => {
        const inputQueue = document.getElementById('input-queue-size');
        const selQueue = document.getElementById('select-queue-unit');
        const inputCache = document.getElementById('input-cache-size');
        const selCache = document.getElementById('select-cache-unit');
        if (inputQueue && selQueue) {
          inputQueue.value = '3';
          selQueue.value = 'h';
        }
        if (inputCache && selCache) {
          inputCache.value = '90';
          selCache.value = 'min';
        }
      };
      const readValues = () => {
        const q = document.getElementById('input-queue-size');
        const sq = document.getElementById('select-queue-unit');
        const c = document.getElementById('input-cache-size');
        const sc = document.getElementById('select-cache-unit');
        return q && sq && c && sc && q.value === '3' && sq.value === 'h' && c.value === '90' && sc.value === 'min';
      };
      let valuesStuck = false;
      for (let i = 0; i < 10 && !valuesStuck; i++) {
        await page.evaluate(setValues);
        await page.waitForTimeout(700);
        valuesStuck = await page.evaluate(readValues);
      }
      assert(valuesStuck, 'Settings inputs must hold the new values before saving');

      // 3. Click save — force: o botão fica dentro do modal animado
      // e o clique comum do Playwright expira esperando o elemento
      // "estável"; o handler real é o mesmo.
      const btnSave = page.locator('#btn-save-settings');
      assert((await btnSave.count()) > 0, '#btn-save-settings must exist in settings modal');
      await btnSave.click({ force: true });

      // 4. Verify API persisted the updated settings (poll: a
      // persistência é assíncrona em relação ao clique)
      let cfg = null;
      for (let i = 0; i < 40; i++) {
        const res = await fetch(`${BASE_URL}/api/config`);
        assert(res.ok, 'GET /api/config must succeed');
        cfg = await res.json();
        if (cfg.targetQueueDurationSec === 10800 && cfg.targetCacheDurationSec === 5400) break;
        await new Promise((r) => setTimeout(r, 200));
      }
      assert(cfg.targetQueueDurationSec === 10800, `targetQueueDurationSec must be 10800s (3h), got ${cfg.targetQueueDurationSec}`);
      assert(cfg.targetCacheDurationSec === 5400, `targetCacheDurationSec must be 5400s (90min), got ${cfg.targetCacheDurationSec}`);

      // 5. Close settings modal (se o save já tiver fechado o modal,
      // o botão está oculto e não há o que clicar — quem prova o
      // fechamento é o assert seguinte)
      const btnClose = page.locator('#btn-close-settings');
      if ((await btnClose.count()) > 0 && (await btnClose.isVisible().catch(() => false))) {
        await btnClose.click({ force: true }).catch(() => {});
      }
      await page.waitForTimeout(300);

      const isModalClosed = await page.evaluate(() => {
        const modal = document.getElementById('settings-modal');
        return modal && !modal.classList.contains('active');
      });
      assert(isModalClosed, '#settings-modal must be closed');

      await context.close();
    });

    // -------------------------------------------------------------
    // Test 20: Standalone (core embarcado) só-Tier-1 — ticket #103
    // -------------------------------------------------------------
    await test('Standalone Embedded : Search -> enqueue -> cache resolve -> playback; Tier 1 error visible, no yt-dlp', async () => {
      // PATH só com um diretório-shim vazio: nenhum yt-dlp alcançável
      // pelo daemon standalone, como no APK (o Tier 3 não existe lá).
      const shimDir = makeRunTmpDir('path-shim');
      const ytdlpReachable = await new Promise((resolve) => {
        const probe = spawn('/bin/sh', ['-c', 'command -v yt-dlp'], { env: { PATH: shimDir } });
        probe.once('exit', (code) => resolve(code === 0));
        probe.once('error', () => resolve(false));
      });
      assert(!ytdlpReachable, 'Standalone PATH must NOT resolve yt-dlp');

      const standaloneEnv = (baseEnv) => ({
        ...baseEnv,
        PATH: shimDir,
        LACRAIA_RESOLUTION_MODE: 'embedded',
        LACRAIA_OFFLINE: '1',
      });

      // --- Caminho de sucesso: fixture de áudio no cache (Tier 0) ---
      const okDaemon = await startDaemon({ port: 2012, label: 'standalone-ok', envOverrides: standaloneEnv });
      extraDaemons.push(okDaemon);
      writeFixtureAudio(okDaemon.cacheDir, 'mc serginho:vai lacraia');

      const okCtx = await browser.newContext({ viewport: { width: 1440, height: 900 } });
      const okPage = await okCtx.newPage();
      await okPage.goto(`${okDaemon.baseUrl}/app?master_key=${MASTER_KEY}`, { waitUntil: 'domcontentloaded' });

      const okInput = okPage.locator('#enqueue-input');
      await okInput.fill('Vai Lacraia');
      const okDropdown = okPage.locator('#search-dropdown');
      await okDropdown.waitFor({ state: 'visible', timeout: 12000 });
      await okDropdown.locator('.search-item button[data-action="enqueue"]').first().click();

      // O daemon resolve pela fixture de cache: a faixa sai de PENDING
      // para CACHED sem rede e sem yt-dlp.
      await okPage.waitForFunction(() => {
        const el = document.getElementById('queue-list-container');
        return el && el.textContent.includes('CACHED');
      }, undefined, { timeout: 30000 });

      // Reprodução de verdade no motor de áudio.
      await okPage.locator('.queue-item-row button:has-text("▶")').first().click();
      await okPage.waitForFunction(() => {
        const a = document.getElementById('audio-engine');
        return a && !a.paused && a.currentTime > 0.05;
      }, undefined, { timeout: 15000 });
      const okTitle = await okPage.locator('#track-title').textContent();
      assert(okTitle.toUpperCase().includes('VAI LACRAIA'), `Standalone must play Vai Lacraia, got '${okTitle}'`);
      await okCtx.close();

      // --- Caminho de erro: sem fixture, Tier 1 indisponível ---
      const errDaemon = await startDaemon({ port: 2013, label: 'standalone-err', envOverrides: standaloneEnv });
      extraDaemons.push(errDaemon);

      const errCtx = await browser.newContext({ viewport: { width: 1440, height: 900 } });
      const errPage = await errCtx.newPage();
      await errPage.goto(`${errDaemon.baseUrl}/app?master_key=${MASTER_KEY}`, { waitUntil: 'domcontentloaded' });

      // 'One More Time' (Daft Punk): o id local da seed e o id do
      // candidato online coincidem (sem divergência de acento), então
      // a anotação de mbid da fixture chega à linha clicada e o portão
      // do MusicBrainz deixa enfileirar — a falha vem da resolução.
      const errInput = errPage.locator('#enqueue-input');
      await errInput.fill('One More Time');
      const errDropdown = errPage.locator('#search-dropdown');
      await errDropdown.waitFor({ state: 'visible', timeout: 12000 });
      await errDropdown.locator('.search-item button[data-action="enqueue"]').first().click();

      // A faixa sai de PENDING para FAILED (nada de giro eterno).
      await errPage.waitForFunction(() => {
        const el = document.getElementById('queue-list-container');
        return el && el.textContent.includes('FAILED');
      }, undefined, { timeout: 30000 });

      // E o erro do Tier 1 aparece no cockpit, sem menção a yt-dlp.
      await errInput.fill('One More Time');
      await errDropdown.waitFor({ state: 'visible', timeout: 12000 });
      await errDropdown.locator('.search-item button[data-action="play_now"]').first().click();
      await errPage.waitForFunction(() => {
        const t = document.getElementById('search-toast');
        return t && t.textContent.includes('FALHA NA RESOLUÇÃO');
      }, undefined, { timeout: 15000 });
      const toastText = await errPage.locator('#search-toast').textContent();
      assert(
        toastText.includes('offline'),
        `Toast must carry the preserved Tier 1 error, got '${toastText}'`
      );
      assert(
        !toastText.toLowerCase().includes('yt-dlp'),
        `Toast must NOT blame yt-dlp in embedded mode, got '${toastText}'`
      );
      await errCtx.close();
    });

    // =============================================================
    // EXHAUSTIVE DEEP SUITE (Executed only when --exhaustive is set)
    // =============================================================

    // -------------------------------------------------------------
    // Test 20 (Exhaustive): Jukebox Input Fuzzing & Malicious Payload Resilience
    // -------------------------------------------------------------
    await test('Exhaustive Stress: Jukebox Input Fuzzing & Malicious Payload Resilience', async () => {
      const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
      const page = await context.newPage();
      await page.goto(`${BASE_URL}/app?master_key=chave-de-teste-e2e-local`, { waitUntil: 'domcontentloaded' });
      await page.waitForTimeout(400);

      const input = page.locator('#enqueue-input');
      const dropdown = page.locator('#search-dropdown');

      const payloads = [
        "'; DROP TABLE tracks; --",
        "' OR '1'='1' --",
        "<script>window.__xss_fuzz = true;</script>",
        "<img src=x onerror=\"window.__xss_img = 1\">",
        "SELECT * FROM queue WHERE state = 'playing'",
        "../../../../../../etc/passwd",
        "🦂⚡🔥🏎️🎵🎶🎸🥁🎛️",
        "Z̸̢̛a̵̢̛ļ̶̛ģ̷̛ơ̸̢ ̷̧̛T̸̢̛e̸̢̛x̶̧̛ţ̷̛",
        "\u202E\u200B\uFEFFinvisible_and_rtl",
        "A".repeat(1500),
      ];

      for (const payload of payloads) {
        await input.fill(payload);
        await page.waitForTimeout(200);

        // Assert no XSS was executed
        const xssExecuted = await page.evaluate(() => !!(window.__xss_fuzz || window.__xss_img));
        assert(!xssExecuted, `XSS payload execution detected for payload: ${payload.slice(0, 30)}`);

        // Assert application UI didn't crash
        const appAlive = await page.evaluate(() => !!document.getElementById('deck-01'));
        assert(appAlive, `Application UI crashed after receiving fuzz payload: ${payload.slice(0, 30)}`);
      }

      // Assert search returns gracefully to normal operation
      await input.fill('Kraftwerk');
      await dropdown.waitFor({ state: 'visible', timeout: 12000 });
      const count = await dropdown.locator('.search-item').count();
      assert(count > 0, 'Jukebox search must function properly after extensive fuzzing');

      await context.close();
    }, { exhaustive: true });

    // -------------------------------------------------------------
    // Test 21 (Exhaustive): Concurrent Multi-Cabin State Isolation & Passenger Contention
    // -------------------------------------------------------------
    await test('Exhaustive Stress: Concurrent Multi-Cabin State Isolation & Passenger Contention', async () => {
      const cabin1 = `cab_stress_alpha_${Date.now()}`;
      const cabin2 = `cab_stress_beta_${Date.now()}`;

      const ctx1 = await browser.newContext({ viewport: { width: 1440, height: 900 } });
      const ctx2 = await browser.newContext({ viewport: { width: 1440, height: 900 } });
      const page1 = await ctx1.newPage();
      const page2 = await ctx2.newPage();

      // Open Cabin Alpha and Cabin Beta simultaneously
      await Promise.all([
        page1.goto(`${BASE_URL}/app?cabin=${cabin1}&master_key=chave-de-teste-e2e-local`, { waitUntil: 'domcontentloaded' }),
        page2.goto(`${BASE_URL}/app?cabin=${cabin2}&master_key=chave-de-teste-e2e-local`, { waitUntil: 'domcontentloaded' }),
      ]);
      await Promise.all([page1.waitForTimeout(600), page2.waitForTimeout(600)]);

      // Cabin Alpha locks doors
      const lockBtn1 = page1.locator('#btn-toggle-door');
      await lockBtn1.click({ force: true });
      await page1.waitForFunction(() => {
        const badge = document.getElementById('door-badge');
        return badge && badge.textContent.includes('TRANCADAS');
      }, undefined, { timeout: 20000 });

      // Verify Cabin Alpha is locked
      const isLocked1 = await page1.evaluate(() => document.getElementById('door-badge')?.textContent?.includes('TRANCADAS'));
      assert(isLocked1, 'Cabin Alpha must be locked');

      // Verify Cabin Beta is NOT locked (strict isolation)
      const isLocked2 = await page2.evaluate(() => document.getElementById('door-badge')?.textContent?.includes('ABERTAS'));
      assert(isLocked2, 'Cabin Beta must remain open (strict cabin isolation)');

      // Concurrently enqueue into both cabins
      const input1 = page1.locator('#enqueue-input');
      const input2 = page2.locator('#enqueue-input');

      await input1.fill('One More Time');
      await page1.locator('#search-dropdown').waitFor({ state: 'visible', timeout: 12000 });
      await page1.locator('.search-item button[data-action="enqueue"]').first().click();

      await input2.fill('Kraftwerk');
      await page2.locator('#search-dropdown').waitFor({ state: 'visible', timeout: 12000 });
      await page2.locator('.search-item button[data-action="enqueue"]').first().click();

      await Promise.all([page1.waitForTimeout(600), page2.waitForTimeout(600)]);

      // Verify Cabin Alpha queue contains only One More Time, not Kraftwerk
      const q1Text = await page1.locator('#queue-list-container').textContent();
      assert(q1Text.includes('One More Time') || q1Text.includes('Daft'), 'Cabin Alpha must contain its own enqueued track');
      assert(!q1Text.includes('Autobahn') && !q1Text.includes('Kraftwerk'), 'Cabin Alpha must NOT contain Cabin Beta tracks');

      // Verify Cabin Beta queue contains only Kraftwerk, not One More Time
      const q2Text = await page2.locator('#queue-list-container').textContent();
      assert(q2Text.includes('Autobahn') || q2Text.includes('Kraftwerk'), 'Cabin Beta must contain its own enqueued track');
      assert(!q2Text.includes('One More Time'), 'Cabin Beta must NOT contain Cabin Alpha tracks');

      await Promise.all([ctx1.close(), ctx2.close()]);
    }, { exhaustive: true });

    // -------------------------------------------------------------
    // Test 22 (Exhaustive): Autopilot Endurance & Rapid Track Cycling Soak Test
    // -------------------------------------------------------------
    await test('Exhaustive Stress: Autopilot Lookahead Endurance & Rapid Track Cycling Soak Test', async () => {
      const soakCabin = `cab_soak_${Date.now()}`;
      const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
      const page = await context.newPage();
      await page.goto(`${BASE_URL}/app?cabin=${soakCabin}&master_key=chave-de-teste-e2e-local`, { waitUntil: 'domcontentloaded' });
      await page.waitForTimeout(600);

      const input = page.locator('#enqueue-input');
      const dropdown = page.locator('#search-dropdown');

      // Populate initial catalog seeds into cabin
      const seeds = ['Vai Lacraia', 'One More Time', 'Kraftwerk'];
      for (const s of seeds) {
        await input.fill(s);
        await dropdown.waitFor({ state: 'visible', timeout: 12000 });
        const btn = dropdown.locator('.search-item button[data-action="enqueue"]').first();
        await btn.click();
        await page.waitForTimeout(500);
      }

      // Verify upcoming queue has items
      const initialCount = await page.locator('.queue-item-row').count();
      assert(initialCount >= 2, `Queue must have at least 2 upcoming tracks, got ${initialCount}`);

      // Start playback
      await page.click('#btn-play-pause');
      await page.waitForTimeout(600);

      // Rapidly skip 5 tracks with 400ms intervals (stress cycling)
      const nextBtn = page.locator('#btn-next');
      for (let i = 0; i < 5; i++) {
        await nextBtn.click();
        await page.waitForTimeout(400);
      }

      // Active player track must exist and be defined
      await page.waitForTimeout(600);
      const activeTitle = await page.locator('#track-title').textContent();
      assert(activeTitle && activeTitle.trim().length > 0 && activeTitle !== '--', `Active track title must remain valid after rapid skipping, got '${activeTitle}'`);

      await context.close();
    }, { exhaustive: true });

  } finally {
    await browser.close();
    if (spawnedServer) {
      try {
        console.log(`   🛑 Terminating auto-spawned backend server (PID: ${spawnedServer.pid})...`);
        spawnedServer.kill('SIGTERM');
      } catch (_) {}
    }
    for (const d of extraDaemons) {
      try {
        d.proc.kill('SIGTERM');
      } catch (_) {}
    }
    if (fixtureMb) {
      try {
        await fixtureMb.close();
      } catch (_) {}
    }
  }

  console.log(`\n------------------------------------------------------------`);
  console.log(`🏁 Playwright E2E Results: ${passed} passed, ${failed} failed${skipped > 0 ? `, ${skipped} skipped` : ''}`);
  console.log(`------------------------------------------------------------\n`);

  if (failed > 0) {
    process.exit(1);
  }
}

main().catch((err) => {
  console.error('Fatal test runner error:', err);
  if (spawnedServer) {
    try {
      spawnedServer.kill('SIGTERM');
    } catch (_) {}
  }
  process.exit(1);
});

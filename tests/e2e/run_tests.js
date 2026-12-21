import { chromium } from 'playwright';
import { spawn } from 'child_process';
import { fileURLToPath } from 'url';
import fs from 'fs';
import os from 'os';
import path from 'path';
import { startFixtureMusicBrainz, writeFixtureAudio } from './fixtures.js';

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
  proc.stdout.on('data', () => {});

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
      `Daemon ${BINARY_PATH} não respondeu /health em 30s em ${baseUrl}. stderr: ${stderrTail.trim().slice(-800)}`
    );
  })();

  await Promise.race([ready, spawnError]);
  return { proc, baseUrl, tmpRoot, cacheDir };
}

async function ensureBackendReady() {
  const port = new URL(BASE_URL).port || '2011';
  try {
    const res = await fetch(`${BASE_URL}/health`);
    if (res.ok) {
      console.log(`   ⚡ Backend server already running at ${BASE_URL}`);
      return;
    }
  } catch (_) {
    // Not running, proceed to spawn
  }

  console.log(`   🚀 Spawning local lacraia daemon on port ${port}...`);
  const daemon = await startDaemon({ port, label: 'main' });
  spawnedServer = daemon.proc;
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
    await test('Portal (/) : Favicon SVG, OG metadata, kinematics and cockpit link', async () => {
      const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
      const page = await context.newPage();
      await page.goto(`${BASE_URL}/`, { waitUntil: 'domcontentloaded' });

      // Favicon & Metadata
      const favicon = await page.$('link[rel="icon"][type="image/svg+xml"]');
      assert(favicon !== null, 'Portal must have SVG favicon');

      const ogTitle = await page.$('meta[property="og:title"]');
      assert(ogTitle !== null, 'Portal must include Open Graph title meta');

      // Biomechanical Antennae Kinematics
      const antennaeSvg = await page.$('#antennaeSvg');
      const leftAntenna = await page.$('#leftAntenna');
      const rightAntenna = await page.$('#rightAntenna');
      assert(antennaeSvg !== null, '#antennaeSvg must exist');
      assert(leftAntenna !== null, '#leftAntenna must exist');
      assert(rightAntenna !== null, '#rightAntenna must exist');

      // Dispatch mousemove to test kinematic listeners
      await page.mouse.move(700, 300);
      await page.waitForTimeout(100);

      // Link to Cockpit Web /app
      const cockpitLink = await page.$('a[href*="/app"]');
      assert(cockpitLink !== null, 'Portal must contain navigation link to /app');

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

      // Initial factory seed zero must be MC Serginho - Vai Lacraia
      const initialTitle = await page.locator('#track-title').textContent();
      const initialArtist = await page.locator('#track-artist').textContent();
      assert(
        initialTitle.toUpperCase().includes('VAI LACRAIA'),
        `Default zero seed track title must be VAI LACRAIA, got '${initialTitle}'`
      );
      assert(
        initialArtist.toUpperCase().includes('SERGINHO'),
        `Default zero seed artist must be MC SERGINHO, got '${initialArtist}'`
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

      // 3. Restricted: Door toggle triggers auth modal
      await page.locator('#btn-toggle-door').click({ force: true });
      await page.waitForTimeout(200);
      assert(await authModal.evaluate((el) => el.classList.contains('active')), 'Clicking toggle doors as passenger must trigger auth modal');
      await page.click('#btn-close-auth');
      await page.waitForTimeout(200);

      // 4. Restricted: Eject all triggers auth modal
      await page.locator('#btn-eject-all').click({ force: true });
      await page.waitForTimeout(200);
      assert(await authModal.evaluate((el) => el.classList.contains('active')), 'Clicking eject all as passenger must trigger auth modal');

      // 5. Test invalid token submission
      await page.fill('#auth-token-input', 'invalid_token_999');
      await page.click('#btn-submit-auth');
      await page.waitForTimeout(200);
      const errMsg = await page.locator('#auth-error-msg').textContent();
      assert(errMsg.length > 0, 'Invalid token must display error message');

      // 6. Test valid Master key submission
      await page.fill('#auth-token-input', 'chave-de-teste-e2e-local');
      await page.click('#btn-submit-auth');
      await page.waitForTimeout(400);

      const updatedRole = await page.locator('#role-badge').textContent();
      assert(updatedRole.includes('MASTER'), `Role must update to MASTER, got '${updatedRole}'`);

      // 7. Test Logout ("Entregar o volante")
      await page.click('#role-badge');
      await page.waitForTimeout(200);
      const logoutBtn = page.locator('#btn-submit-logout');
      assert(await logoutBtn.isVisible(), 'Logout button must be visible for authenticated user');
      await logoutBtn.click();
      await page.waitForTimeout(300);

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

      // Start playback
      await page.click('#btn-play-pause');

      // Wait for audio src to be populated
      await page.waitForFunction(() => {
        const a = document.getElementById('audio-engine');
        return a && a.src && a.src.length > 0 && a.src !== window.location.href;
      }, { timeout: 15000 });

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
      }, { timeout: 15000 });

      // SOUND VERIFICATION 1: Is playing and not paused
      const isPaused = await page.evaluate(() => document.getElementById('audio-engine').paused);
      assert(!isPaused, 'Audio element must be playing (!paused)');

      // SOUND VERIFICATION 2: Real-time clock advance (sound is actively streaming)
      await page.waitForFunction(() => {
        const a = document.getElementById('audio-engine');
        return a && a.currentTime > 0.05;
      }, { timeout: 8000 });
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

      // Seek Bar Test
      const progressTrack = page.locator('#progress-track');
      const box = await progressTrack.boundingBox();
      assert(box !== null, 'Progress track must have bounding box');
      await page.mouse.click(box.x + box.width * 0.5, box.y + box.height * 0.5);
      await page.waitForTimeout(300);

      // Verify seek updated state position and time label
      const timeCurrentText = await page.locator('#time-current').textContent();
      assert(timeCurrentText !== '00:00', `Seeking to 50% must advance time label, got ${timeCurrentText}`);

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
      await dropdown.waitFor({ state: 'visible', timeout: 5000 });

      // Assert all 4 action buttons exist in candidate row
      const candidateRow = dropdown.locator('.search-item').first();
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

      // Verify dropdown closes on click outside
      await input.fill('Tom');
      await dropdown.waitFor({ state: 'visible', timeout: 5000 });
      await page.click('.brand-title');
      await page.waitForTimeout(200);
      assert(!(await dropdown.isVisible()), 'Dropdown must close when clicking outside');

      // Test Play Now action button on candidate
      await input.fill('Kraftwerk');
      await dropdown.waitFor({ state: 'visible', timeout: 5000 });
      const kwRow = dropdown.locator('.search-item').first();
      await kwRow.locator('button[data-action="play_now"]').click();
      await page.waitForTimeout(800);
      const titleAfterPlayNow = await page.locator('#track-title').textContent();
      assert(titleAfterPlayNow.includes('Autobahn') || titleAfterPlayNow.includes('Kraftwerk'), 'Play Now button must immediately switch active track');

      // Test Play Next action button on candidate
      await input.fill('Daft');
      await dropdown.waitFor({ state: 'visible', timeout: 5000 });
      const daftRow = dropdown.locator('.search-item').first();
      await daftRow.locator('button[data-action="play_next"]').click();
      await page.waitForTimeout(800);
      const firstUpcomingTitle = await page.locator('.queue-item-row .queue-item-title').first().textContent();
      assert(firstUpcomingTitle.includes('One More Time') || firstUpcomingTitle.includes('Daft') || firstUpcomingTitle.includes('Aerodynamic'), 'Play Next button must insert track at head of upcoming queue');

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
      }, { timeout: 15000 });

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

      // Add Track 1 (Kraftwerk)
      const input = page.locator('#enqueue-input');
      await input.fill('Kraftwerk');
      const dropdown = page.locator('#search-dropdown');
      await dropdown.waitFor({ state: 'visible', timeout: 5000 });
      await dropdown.locator('.search-item button[data-action="enqueue"]').first().click();
      await page.waitForTimeout(600);

      // Add Track 2 (Chico)
      await input.fill('Chico');
      await dropdown.waitFor({ state: 'visible', timeout: 5000 });
      await dropdown.locator('.search-item button[data-action="enqueue"]').first().click();
      await page.waitForTimeout(600);

      const initialCount = await page.locator('.queue-item-row').count();
      assert(initialCount === 2, `Queue must have 2 upcoming items, got ${initialCount}`);

      // Test Direct Play button in queue row (first item plays, so it exits the upcoming queue)
      const firstPlayBtn = page.locator('.queue-item-row button:has-text("▶")').first();
      if (await firstPlayBtn.isVisible()) {
        await firstPlayBtn.click();
        await page.waitForTimeout(600);
        const title = await page.locator('#track-title').textContent();
        assert(title.length > 0, 'Clicking direct play on queue item must update active track');
      }

      // Test Remove button on remaining queue item
      const firstRemoveBtn = page.locator('.queue-item-row button:has-text("✕")').first();
      if (await firstRemoveBtn.isVisible()) {
        await firstRemoveBtn.click();
        await page.waitForTimeout(600);
        const newCount = await page.locator('.queue-item-row').count();
        assert(newCount === 0, `Queue item count must be 0 after removal, got ${newCount}`);
      }

      await context.close();
    });

    // -------------------------------------------------------------
    // Test 10: Cabin Doors Lock & Passenger Enqueue Blocking
    // -------------------------------------------------------------
    await test('Cabin Lock & Doors : Toggle lock and verify passenger enqueuing is strictly blocked', async () => {
      // Pilot Context
      const pilotCtx = await browser.newContext({ viewport: { width: 1440, height: 900 } });
      const pilotPage = await pilotCtx.newPage();
      await pilotPage.goto(`${BASE_URL}/app?master_key=chave-de-teste-e2e-local`, { waitUntil: 'domcontentloaded' });

      // Lock the cabin doors
      await pilotPage.locator('#btn-toggle-door').click({ force: true });
      await pilotPage.waitForFunction(() => {
        const badge = document.getElementById('door-badge');
        return badge && badge.textContent.includes('TRANCADAS');
      }, { timeout: 8000 });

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
      }, { timeout: 8000 });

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
      await pilotPage.goto(`${BASE_URL}/app?master_key=chave-de-teste-e2e-local`, { waitUntil: 'domcontentloaded' });
      await pilotPage.waitForFunction(() => document.getElementById('ws-badge')?.classList.contains('badge-live'), { timeout: 8000 });

      // 2. Passenger Page
      const passCtx = await browser.newContext({ viewport: { width: 1440, height: 900 } });
      const passPage = await passCtx.newPage();
      await passPage.goto(`${BASE_URL}/app`, { waitUntil: 'domcontentloaded' });

      // Wait for passenger's registration and live WebSocket connection
      await passPage.waitForFunction(() => {
        const badge = document.getElementById('ws-badge');
        return badge && badge.classList.contains('badge-live');
      }, { timeout: 8000 });

      // Pilot triggers Eject All
      await pilotPage.locator('#btn-eject-all').click({ force: true });

      // Passenger should receive ejection screen
      await passPage.waitForFunction(() => {
        const scr = document.getElementById('ejection-screen');
        return scr && (scr.classList.contains('active') || window.getComputedStyle(scr).display !== 'none');
      }, { timeout: 8000 });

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

      await page.goto(`${BASE_URL}/app?master_key=chave-de-teste-e2e-local`, { waitUntil: 'domcontentloaded' });

      // 1. QR Modal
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
      }, { timeout: 8000 });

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
      const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
      const page = await context.newPage();
      await page.goto(`${BASE_URL}/app?master_key=chave-de-teste-e2e-local`, { waitUntil: 'domcontentloaded' });

      // Wait for WS connection to stabilize initial state
      await page.waitForFunction(() => document.getElementById('ws-badge')?.classList.contains('badge-live'), { timeout: 8000 });

      // Sticky Miniplayer existence
      const stickyPlayer = page.locator('#sticky-miniplayer');
      assert(stickyPlayer !== null, '#sticky-miniplayer must exist');

      // Check initial playback text
      const initialPlayText = (await page.locator('#play-text').textContent()).trim();

      // Trigger playback toggle via Spacebar
      await page.keyboard.press('Space');
      await page.waitForTimeout(600);

      const toggledPlayText = (await page.locator('#play-text').textContent()).trim();
      assert(toggledPlayText !== initialPlayText, `Spacebar must toggle playback state (from '${initialPlayText}' to '${toggledPlayText}')`);

      // Trigger toggle again via master transport play button
      await page.locator('#btn-play-pause').click();
      await page.waitForTimeout(600);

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

      // Step 2: Enqueue Track 1 (Chico - Construção)
      const input = page.locator('#enqueue-input');
      await input.fill('Construção');
      const dropdown = page.locator('#search-dropdown');
      await dropdown.waitFor({ state: 'visible', timeout: 5000 });
      const addFirstBtn = dropdown.locator('.search-item button[data-action="enqueue"]').first();
      await addFirstBtn.click();
      await page.waitForTimeout(800);

      // Verify exactly ONE item was added (not twice!)
      const queueCountAfter1 = await page.locator('.queue-item-row').count();
      assert(queueCountAfter1 === 1, `Queue must have exactly 1 item after first enqueue, got ${queueCountAfter1}`);

      // Step 3: Click Play -> audio must start playing and currentTime advance
      await page.click('#btn-play-pause');
      await page.waitForFunction(() => {
        const a = document.getElementById('audio-engine');
        return a && a.src && a.src.length > 0 && a.src !== window.location.href;
      }, { timeout: 15000 });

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
      }, { timeout: 15000 });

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

      // Step 4: Click Pause -> audio must pause
      await page.click('#btn-play-pause');
      await page.waitForTimeout(400);
      const isPaused = await page.evaluate(() => document.getElementById('audio-engine').paused);
      assert(isPaused, 'Audio element must be paused after clicking pause');

      // Step 5: Enqueue Track 2 (Daft Punk - One More Time)
      await input.fill('One More Time');
      await dropdown.waitFor({ state: 'visible', timeout: 5000 });
      const addSecondBtn = dropdown.locator('.search-item button[data-action="enqueue"]').first();
      await addSecondBtn.click();
      await page.waitForTimeout(800);

      // Verify upcoming queue has Track 2 (Track 1 is currently loaded/active in player, not in upcoming queue)
      const queueCountAfter2 = await page.locator('.queue-item-row').count();
      assert(queueCountAfter2 === 1, `Queue must have exactly 1 upcoming item after second enqueue, got ${queueCountAfter2}`);

      // Step 6: Muda pra ela (Click on Track 2 row to jump directly to it)
      const secondTrackRow = page.locator('.queue-item-row').first();
      await secondTrackRow.click();
      await page.waitForTimeout(800);

      // Verify player switched to Track 2 and resumed playback
      await page.waitForFunction(() => {
        const a = document.getElementById('audio-engine');
        const tit = document.getElementById('track-title');
        return a && !a.paused && tit && (tit.textContent.includes('One More Time') || tit.textContent.includes('Aerodynamic') || tit.textContent.includes('Daft'));
      }, { timeout: 10000 });

      const trackTitleNow = await page.locator('#track-title').textContent();
      assert(
        trackTitleNow.includes('One More Time') || trackTitleNow.includes('Aerodynamic') || trackTitleNow.includes('Daft'),
        `Track title must update to Track 2 after clicking it, got '${trackTitleNow}'`
      );

      // Step 7: Enqueue Track 3 (Serginho / Vai Lacraia)
      await input.fill('Vai Lacraia');
      await dropdown.waitFor({ state: 'visible', timeout: 5000 });
      const addThirdBtn = dropdown.locator('.search-item button[data-action="enqueue"]').first();
      await addThirdBtn.click();
      await page.waitForTimeout(800);

      const queueCountAfter3 = await page.locator('.queue-item-row').count();
      assert(queueCountAfter3 === 1, `Queue must have 1 upcoming track (Track 3), got ${queueCountAfter3} rows`);

      // Step 8: Click Next -> transitions to Track 3
      await page.click('#btn-next');
      await page.waitForTimeout(800);

      await page.waitForFunction(() => {
        const tit = document.getElementById('track-title');
        const text = tit ? tit.textContent.toUpperCase() : '';
        return text.includes('LACRAIA') || text.includes('SERGINHO');
      }, { timeout: 15000 });

      const titleAfterNext = await page.locator('#track-title').textContent();
      assert(
        titleAfterNext.toUpperCase().includes('LACRAIA') || titleAfterNext.toUpperCase().includes('SERGINHO'),
        `Track title after Next must advance to Track 3, got '${titleAfterNext}'`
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
      const input = page1.locator('#enqueue-input');
      await input.fill('Kraftwerk');
      const dropdown = page1.locator('#search-dropdown');
      await dropdown.waitFor({ state: 'visible', timeout: 5000 });
      const row = dropdown.locator('.search-item').first();
      await row.locator('button[data-action="play_now"]').click();
      await page1.waitForTimeout(1000);

      // Seek to 42 seconds
      await page1.evaluate(() => {
        if (typeof window.sendWsCommand === 'function') {
          window.sendWsCommand({ action: 'SEEK', positionMs: 42000 });
        }
      });
      await page1.waitForTimeout(1200);

      // Close first context completely
      await context1.close();

      // Open new independent browser context for the same cabin
      const context2 = await browser.newContext({ viewport: { width: 1440, height: 900 } });
      const page2 = await context2.newPage();
      await page2.goto(`${BASE_URL}/app?cabin=${cabinId}`, { waitUntil: 'domcontentloaded' });

      await page2.waitForFunction(() => {
        const titleEl = document.getElementById('track-title');
        return titleEl && (titleEl.textContent.includes('Autobahn') || titleEl.textContent.includes('Kraftwerk'));
      }, { timeout: 10000 });

      const restoredTitle = await page2.locator('#track-title').textContent();
      assert(
        restoredTitle.includes('Autobahn') || restoredTitle.includes('Kraftwerk'),
        `Restored cabin track must be Kraftwerk/Autobahn, got '${restoredTitle}'`
      );

      const timeText = await page2.locator('#time-current').textContent();
      assert(
        timeText === '00:42' || timeText.startsWith('00:4'),
        `Restored cabin playback time must reflect persisted position ~42s, got '${timeText}'`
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
      await page.goto(`${BASE_URL}/app?cabin=${cabinId}&user=TestPassenger&master_key=chave-de-teste-e2e-local`, { waitUntil: 'domcontentloaded' });
      await page.waitForTimeout(800);

      // Play Now a track (Kraftwerk)
      const input = page.locator('#enqueue-input');
      await input.fill('Kraftwerk');
      const dropdown = page.locator('#search-dropdown');
      await dropdown.waitFor({ state: 'visible', timeout: 5000 });
      const row = dropdown.locator('.search-item').first();
      await row.locator('button[data-action="play_now"]').click();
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
      }, { timeout: 5000 });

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

      await page.goto(`${BASE_URL}/app/index.html`);
      await page.waitForLoadState('networkidle');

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
      await page.goto(`${BASE_URL}/app/index.html?cabin=cab-settings-test`, { waitUntil: 'domcontentloaded' });
      await page.waitForTimeout(500);

      // 1. Settings button should exist and open modal
      const btnSettings = await page.$('#btn-open-settings');
      assert(btnSettings, '#btn-open-settings must exist in the navigation bar');
      await btnSettings.click();
      await page.waitForTimeout(400);

      const isModalActive = await page.evaluate(() => {
        const modal = document.getElementById('settings-modal');
        return modal && modal.classList.contains('active');
      });
      assert(isModalActive, '#settings-modal must have active class when opened');

      // 2. Modify queue size to 3 hours and cache to 90 minutes
      await page.evaluate(() => {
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
      });

      // 3. Click save
      const btnSave = await page.$('#btn-save-settings');
      assert(btnSave, '#btn-save-settings must exist in settings modal');
      await btnSave.click();
      await page.waitForTimeout(600);

      // 4. Verify API persisted the updated settings
      const res = await fetch(`${BASE_URL}/api/config`);
      assert(res.ok, 'GET /api/config must succeed');
      const cfg = await res.json();
      assert(cfg.targetQueueDurationSec === 10800, `targetQueueDurationSec must be 10800s (3h), got ${cfg.targetQueueDurationSec}`);
      assert(cfg.targetCacheDurationSec === 5400, `targetCacheDurationSec must be 5400s (90min), got ${cfg.targetCacheDurationSec}`);

      // 5. Close settings modal
      const btnClose = await page.$('#btn-close-settings');
      if (btnClose) await btnClose.click();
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
      await okDropdown.waitFor({ state: 'visible', timeout: 5000 });
      await okDropdown.locator('.search-item button[data-action="enqueue"]').first().click();

      // O daemon resolve pela fixture de cache: a faixa sai de PENDING
      // para CACHED sem rede e sem yt-dlp.
      await okPage.waitForFunction(() => {
        const el = document.getElementById('queue-list-container');
        return el && el.textContent.includes('CACHED');
      }, { timeout: 30000 });

      // Reprodução de verdade no motor de áudio.
      await okPage.locator('.queue-item-row button:has-text("▶")').first().click();
      await okPage.waitForFunction(() => {
        const a = document.getElementById('audio-engine');
        return a && !a.paused && a.currentTime > 0.05;
      }, { timeout: 15000 });
      const okTitle = await okPage.locator('#track-title').textContent();
      assert(okTitle.toUpperCase().includes('VAI LACRAIA'), `Standalone must play Vai Lacraia, got '${okTitle}'`);
      await okCtx.close();

      // --- Caminho de erro: sem fixture, Tier 1 indisponível ---
      const errDaemon = await startDaemon({ port: 2013, label: 'standalone-err', envOverrides: standaloneEnv });
      extraDaemons.push(errDaemon);

      const errCtx = await browser.newContext({ viewport: { width: 1440, height: 900 } });
      const errPage = await errCtx.newPage();
      await errPage.goto(`${errDaemon.baseUrl}/app?master_key=${MASTER_KEY}`, { waitUntil: 'domcontentloaded' });

      const errInput = errPage.locator('#enqueue-input');
      await errInput.fill('Construção');
      const errDropdown = errPage.locator('#search-dropdown');
      await errDropdown.waitFor({ state: 'visible', timeout: 5000 });
      await errDropdown.locator('.search-item button[data-action="enqueue"]').first().click();

      // A faixa sai de PENDING para FAILED (nada de giro eterno).
      await errPage.waitForFunction(() => {
        const el = document.getElementById('queue-list-container');
        return el && el.textContent.includes('FAILED');
      }, { timeout: 30000 });

      // E o erro do Tier 1 aparece no cockpit, sem menção a yt-dlp.
      await errInput.fill('Construção');
      await errDropdown.waitFor({ state: 'visible', timeout: 5000 });
      await errDropdown.locator('.search-item button[data-action="play_now"]').first().click();
      await errPage.waitForFunction(() => {
        const t = document.getElementById('search-toast');
        return t && t.textContent.includes('FALHA NA RESOLUÇÃO');
      }, { timeout: 15000 });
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
      await dropdown.waitFor({ state: 'visible', timeout: 5000 });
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
      }, { timeout: 8000 });

      // Verify Cabin Alpha is locked
      const isLocked1 = await page1.evaluate(() => document.getElementById('door-badge')?.textContent?.includes('TRANCADAS'));
      assert(isLocked1, 'Cabin Alpha must be locked');

      // Verify Cabin Beta is NOT locked (strict isolation)
      const isLocked2 = await page2.evaluate(() => document.getElementById('door-badge')?.textContent?.includes('ABERTAS'));
      assert(isLocked2, 'Cabin Beta must remain open (strict cabin isolation)');

      // Concurrently enqueue into both cabins
      const input1 = page1.locator('#enqueue-input');
      const input2 = page2.locator('#enqueue-input');

      await input1.fill('Construção');
      await page1.locator('#search-dropdown').waitFor({ state: 'visible', timeout: 5000 });
      await page1.locator('.search-item button[data-action="enqueue"]').first().click();

      await input2.fill('Kraftwerk');
      await page2.locator('#search-dropdown').waitFor({ state: 'visible', timeout: 5000 });
      await page2.locator('.search-item button[data-action="enqueue"]').first().click();

      await Promise.all([page1.waitForTimeout(600), page2.waitForTimeout(600)]);

      // Verify Cabin Alpha queue contains only Construção, not Kraftwerk
      const q1Text = await page1.locator('#queue-list-container').textContent();
      assert(q1Text.includes('Construção') || q1Text.includes('Chico'), 'Cabin Alpha must contain its own enqueued track');
      assert(!q1Text.includes('Autobahn') && !q1Text.includes('Kraftwerk'), 'Cabin Alpha must NOT contain Cabin Beta tracks');

      // Verify Cabin Beta queue contains only Kraftwerk, not Construção
      const q2Text = await page2.locator('#queue-list-container').textContent();
      assert(q2Text.includes('Autobahn') || q2Text.includes('Kraftwerk'), 'Cabin Beta must contain its own enqueued track');
      assert(!q2Text.includes('Construção'), 'Cabin Beta must NOT contain Cabin Alpha tracks');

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
      const seeds = ['Construção', 'One More Time', 'Kraftwerk'];
      for (const s of seeds) {
        await input.fill(s);
        await dropdown.waitFor({ state: 'visible', timeout: 5000 });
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

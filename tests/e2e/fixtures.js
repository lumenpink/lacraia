// Fixtures herméticas da suíte e2e (ticket #103).
//
// Nenhum cenário depende de rede externa: cada borda externa do core é
// substituída por uma fixture sob controle da suíte.
//
//   * MusicBrainz  -> servidor HTTP local (startFixtureMusicBrainz),
//     apontado pela variável LACRAIA_MUSICBRAINZ_URL do daemon.
//   * Resolução de áudio -> arquivo de áudio fixture gravado no
//     diretório de cache da execução (a "Tier 0" do resolver: hit de
//     cache local, sem YouTube, sem yt-dlp).
//   * Last.fm      -> simplesmente sem LASTFM_API_KEY no ambiente.

import http from 'http';
import fs from 'fs';
import path from 'path';

// Catálogo determinístico da fixture. Os `mbid`s são UUIDs fixos: são a
// prova que o gate MusicBrainz (tickets #102/#114) consome no fluxo
// busca -> fila. Desde o #114 o core não tem seeds: estas gravações
// são a única fonte inicial, e a busca "online" (fixture) e a local
// (depois de persistidas com o mbid) convergem nos mesmos ids
// `artista:título`.
export const FIXTURE_CATALOG = [
  { id: 'mc serginho:vai lacraia', artist: 'MC Serginho', title: 'Vai Lacraia', mbid: '11111111-1111-4111-8111-111111111111', lengthMs: 240000 },
  { id: 'chico buarque:construcao', artist: 'Chico Buarque', title: 'Construção', mbid: '22222222-2222-4222-8222-222222222222', lengthMs: 258000 },
  { id: 'elis regina & tom jobim:aguas de marco', artist: 'Elis Regina & Tom Jobim', title: 'Águas de Março', mbid: '33333333-3333-4333-8333-333333333333', lengthMs: 212000 },
  { id: 'joao gilberto:chega de saudade', artist: 'João Gilberto', title: 'Chega de Saudade', mbid: '44444444-4444-4444-8444-444444444444', lengthMs: 121000 },
  { id: 'jorge ben jor:taj mahal', artist: 'Jorge Ben Jor', title: 'Taj Mahal', mbid: '55555555-5555-4555-8555-555555555555', lengthMs: 184000 },
  { id: 'tim maia:descobridor dos sete mares', artist: 'Tim Maia', title: 'O Descobridor dos Sete Mares', mbid: '66666666-6666-4666-8666-666666666666', lengthMs: 262000 },
  { id: 'cartola:as rosas nao falam', artist: 'Cartola', title: 'As Rosas Não Falam', mbid: '77777777-7777-4777-8777-777777777777', lengthMs: 175000 },
  { id: 'daft punk:one more time', artist: 'Daft Punk', title: 'One More Time', mbid: '88888888-8888-4888-8888-888888888888', lengthMs: 320000 },
  { id: 'kraftwerk:autobahn', artist: 'Kraftwerk', title: 'Autobahn', mbid: '99999999-9999-4999-8999-999999999999', lengthMs: 1360000 },
  { id: 'new order:blue monday', artist: 'New Order', title: 'Blue Monday', mbid: 'aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa', lengthMs: 449000 },
  { id: 'raul seixas:metamorfose ambulante', artist: 'Raul Seixas', title: 'Metamorfose Ambulante', mbid: 'bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb', lengthMs: 230000 },
];

function normalize(s) {
  return s
    .toLowerCase()
    .normalize('NFD')
    .replace(/[̀-ͯ]/g, '');
}

function quotedTerms(query) {
  const terms = [];
  const re = /"([^"]+)"/g;
  let m;
  while ((m = re.exec(query)) !== null) {
    terms.push(normalize(m[1]));
  }
  return terms;
}

function recordingJson(entry) {
  return {
    id: entry.mbid,
    title: entry.title,
    length: entry.lengthMs,
    score: 100,
    'artist-credit': [{ name: entry.artist }],
  };
}

// Responde no formato do MusicBrainz `/ws/2/recording`:
//  - busca (search_tracks): termos entre aspas casam por substring em
//    artista ou título normalizados;
//  - similaridade (find_similar): query `artist:"A" AND recording:"T"`
//    devolve o restante do catálogo (vizinhos determinísticos), sem a
//    própria faixa.
export function fixtureSearchResponse(query, limit) {
  const terms = quotedTerms(query || '');
  let matches;
  if (/\bAND\b/.test(query || '')) {
    const [artistTerm, titleTerm] = terms;
    matches = FIXTURE_CATALOG.filter((e) => {
      const isSelf =
        artistTerm &&
        titleTerm &&
        normalize(e.artist).includes(artistTerm) &&
        normalize(e.title).includes(titleTerm);
      return !isSelf;
    });
  } else {
    matches = FIXTURE_CATALOG.filter((e) =>
      terms.some(
        (t) =>
          t.length >= 3 &&
          (normalize(e.artist).includes(t) || normalize(e.title).includes(t)),
      ),
    );
  }
  const cap = Number.isFinite(limit) && limit > 0 ? limit : matches.length;
  return { recordings: matches.slice(0, cap).map(recordingJson) };
}

// Sobe o servidor fixture do MusicBrainz em porta efêmera.
// Retorna { url, close } — `url` é o valor para LACRAIA_MUSICBRAINZ_URL.
export function startFixtureMusicBrainz() {
  return new Promise((resolve, reject) => {
    const server = http.createServer((req, res) => {
      const u = new URL(req.url, 'http://127.0.0.1');
      if (!u.pathname.endsWith('/ws/2/recording')) {
        res.writeHead(404, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify({ error: 'fixture: not found' }));
        return;
      }
      const query = u.searchParams.get('query') || '';
      const limit = parseInt(u.searchParams.get('limit') || '0', 10);
      const body = fixtureSearchResponse(query, limit);
      res.writeHead(200, { 'Content-Type': 'application/json' });
      res.end(JSON.stringify(body));
    });
    server.on('error', reject);
    server.listen(0, '127.0.0.1', () => {
      const port = server.address().port;
      resolve({
        url: `http://127.0.0.1:${port}/ws/2/recording`,
        close: () => new Promise((r) => server.close(r)),
      });
    });
  });
}

// Áudio fixture: WebM/Opus real de 3 s (seno de 440 Hz, 24 kbps),
// gerado uma única vez com ffmpeg e embutido em base64 para a suíte
// não depender de nenhuma ferramenta externa em tempo de execução.
// O resolver reconhece o arquivo pela Tier 0 (cache local): o nome é o
// "cache stem" da faixa (track_id com não-alfanuméricos virando '_').
export function fixtureCacheStem(trackId) {
  // Espelha o Rust: `c.is_alphanumeric()` é Unicode (letras acentuadas
  // ficam; separadores e espaços viram '_').
  return trackId.replace(/[^\p{L}\p{N}]/gu, '_');
}

// Grava o áudio fixture para TODO o catálogo no cache da execução.
// Assim qualquer faixa que a busca/autopilot enfileirar resolve pela
// Tier 0 — nenhum cenário encosta no YouTube de verdade.
export function writeAllFixtureAudio(cacheDir) {
  for (const entry of FIXTURE_CATALOG) {
    writeFixtureAudio(cacheDir, entry.id);
  }
}

export function writeFixtureAudio(cacheDir, trackId) {
  const filename = `${fixtureCacheStem(trackId)}.webm`;
  const target = path.join(cacheDir, filename);
  fs.mkdirSync(cacheDir, { recursive: true });
  fs.writeFileSync(target, Buffer.from(FIXTURE_AUDIO_BASE64, 'base64'));
  return filename;
}

const FIXTURE_AUDIO_BASE64 = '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';

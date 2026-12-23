# Suíte E2E Playwright — La Craia

Suíte de regressão do cockpit (`site/app`) contra o daemon real,
hermética por desenho (ticket #103; arquitetura em
`docs/architecture.md` §12). Nenhum cenário toca a rede externa:

- **MusicBrainz** é um servidor fixture local (`fixtures.js`), em
  porta efêmera, apontado ao daemon por `LACRAIA_MUSICBRAINZ_URL`.
  O catálogo fixture traz gravações fixas com mbids fixos (desde o
  ticket #114 o core não tem seeds: toda faixa da suíte entra pela
  borda MusicBrainz fixture e é persistida com a prova).
- **Áudio** é fixture de verdade (WebM/Opus de 3 s por faixa),
  gravado no cache da execução: tocar resolve pela Tier 0, sem
  YouTube e sem `yt-dlp`.
- **Last.fm** fica fora: o daemon da suíte nasce sem
  `LASTFM_API_KEY`.

## Pré-requisitos

```sh
cargo build -p lacraia-core   # o binário é target/debug/lacraia
cd tests/e2e
npm ci
npx playwright install chromium
```

## Rodando

```sh
npm test                 # regressão canônica: 20 cenários
npm run test:smoke       # subconjunto smoke sinalizado nos testes
npm run test:exhaustive  # + 3 cenários de estresse (pulados no padrão)
node run_tests.js --only Standalone   # um cenário (trecho do nome)
```

## Garantias do harness

- **Spawn fail-fast**: binário ausente, exit antes do `/health` ou
  timeout abortam nomeando o caminho do binário e a causa (com as
  caudas de stdout/stderr do daemon).
- **Guarda anti-órfão**: se a porta já responde `/health`, a suíte
  aborta — é um daemon de outra execução, cuja fixture já morreu;
  falar com ele degradaria as buscas em silêncio. Encerre-o
  (`pkill -x lacraia`) e rode de novo.
- **Nada suja o repo**: banco e cache de cada daemon nascem em
  diretório temporário por execução (`mkdtemp`), removido ao fim.
  `git status` depois da suíte mostra só o que você já tinha.
- **Cenário standalone**: duas instâncias extras sobem com
  `LACRAIA_RESOLUTION_MODE=embedded`, `LACRAIA_OFFLINE=1` e `PATH`
  restrito a um diretório vazio — sem `yt-dlp` alcançável, como no
  APK — cobrindo o caminho de sucesso (cache → reprodução) e o de
  erro (toast visível, faixa fora de `PENDING`).

Variáveis úteis: `CHROME_PATH` (Chromium próprio em vez do baixado
pelo Playwright) e `LACRAIA_E2E_TMP` (base dos diretórios
temporários; em máquinas com `/tmp` pequeno, aponte para a home).

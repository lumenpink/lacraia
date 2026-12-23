# Changelog — La Craia

Histórico legível por humanos. Entradas anteriores a 2026-12-13 não foram
registradas aqui (o arquivo existia vazio); o histórico completo está nos
commits e tickets da Gambi. Não inventar retroativamente.

## Não lançado

- Esteira migrada por inteiro pro GitHub (ticket #115, absorvendo
  o #107): `.github/workflows/ci.yml` é agora o workflow único —
  checks, build multiarch pra Banca, build dos APKs com o core
  nativo embarcado, publicação pros Generic Packages da Gambi sob a
  versão canônica, bump de versão pelo cccp e notify `ci_ready` pro
  Gossnab com autenticação OIDC (sem segredo). O workflow da forja
  foi removido: nenhum job roda no runner local, nem como
  publicador; casa só entrega, via Kombinat. Contrato novo em
  `docs/ci-e-espelho-github.md`.
- Resultado de busca é sempre MusicBrainz (ticket #114): a prova
  (`mbid`) agora é persistida em `tracks` na entrada e o resultado
  local a devolve gravada — busca offline de faixa cacheada
  enfileira sem 400, sem depender de anotação online. A busca
  online é só MusicBrainz; o Last.fm virou apenas fonte de
  afinidade, e candidato dele só vira faixa depois de validado no
  MusicBrainz. Candidato sem `mbid` não é persistido nem vira
  resultado em nenhum caminho (busca, similaridade, autopilot). As
  seeds foram aposentadas: banco novo nasce vazio. A migração que
  adiciona a coluna `mbid` apaga, na mesma passagem, a linha e o
  arquivo de áudio de toda faixa antiga sem prova, com o relatório
  do que foi apagado gravado no banco (`system_settings`) — fail
  fast anti-legado, sem revalidação. O portão MusicBrainz da fila
  não mudou: sem prova, `400 MUSICBRAINZ_REQUIRED`.
- Mescla de busca reconhece a mesma faixa quando o id difere só
  por acento ou caixa (ticket #111): `merge_search_results` casa
  faixa local com candidato online pela forma normalizada do id
  (`db::strip_accents`, a normalização canônica do projeto) — a
  busca não devolve mais duas linhas para a mesma música quando o
  id local é `chico buarque:construcao` e o online é
  `chico buarque:construção`. A linha resultante é uma só, com o
  id local preservado e o `mbid` do candidato online; ids que
  diferem além de acento/caixa seguem separados. Na suíte e2e,
  'Construção' voltou ao repertório dos cenários de busca, fila e
  ciclo de vida.
- Identidade de pacote do delivery corrigida (ticket #112): o
  `app_id` da frente `[mobile]` do `.gost/delivery.toml` volta a ser
  `in.twolp.lacraia.app`, idêntico ao `applicationId` do app Android —
  a divergência introduzida pelo ticket #82 criara a entrada órfã
  `in.twolp.lacraia` no índice da Pratilera. Nova guarda mecânica em
  `distribution_test.rs` falha se `app_id` e `applicationId`
  divergirem outra vez.
- Suíte e2e Playwright ressuscitada (ticket #103): a suíte
  (`tests/e2e/run_tests.js`) voltou a rodar de ponta a ponta sobre o
  contrato do #102 — 20 cenários verdes e 3 exaustivos pulados por
  padrão. O harness agora spawna o binário certo (`lacraia`, não
  `lacraia-core`) com falha ruidosa nomeando caminho e causa, recusa
  porta ocupada por daemon órfão de outra execução, e roda cada
  execução com DB e cache em diretório temporário próprio (a raiz do
  repo sai limpa). Nenhum cenário toca a rede externa: o MusicBrainz
  é um servidor fixture local (`tests/e2e/fixtures.js`, apontado por
  `LACRAIA_MUSICBRAINZ_URL`) e o áudio vem da Tier 0 (arquivos
  fixture no cache da execução). Cenário novo cobre o standalone
  embarcado só-Tier-1 sem `yt-dlp` no PATH: busca → fila → cache →
  reprodução, e o caminho de erro com toast visível e a faixa fora
  de PENDING. No core, duas bordas viraram configuráveis por
  ambiente para a suíte poder ser hermética: `LACRAIA_MUSICBRAINZ_URL`
  e `LACRAIA_RESOLUTION_MODE=embedded` em `server_from_env`. Os 19
  cenários herdados foram revisados um a um contra o cockpit atual
  (perfil padrão monousuário sem deck-03, player que nasce vazio,
  seek pela duração de catálogo): asserts que mediam comportamento
  aposentado foram corrigidos ou removidos com justificativa no
  laudo do ticket. Desenho em `docs/architecture.md` §12.

- Standalone volta a carregar música (ticket #102): a busca do core
  agora propaga o `mbid` do MusicBrainz em campo explícito e o gate
  da fila (cockpit e `POST /api/queue`) o consome como prova — antes,
  100% dos resultados da própria busca eram recusados e nenhuma
  música entrava na fila no standalone. Busca sem resultado devolve
  lista vazia (acabou a faixa sintética `Tripulação: <termo>`). O
  core ganhou modo de resolução: no embarcado, o fallback `yt-dlp`
  (inexistente no APK) é proibido e a falha devolvida é a original
  do Tier 1 (oxipipe/VisionOS); no servidor, o fallback continua.
  Resolução e download têm teto de tempo (padrão 120 s,
  `LACRAIA_RESOLVE_TIMEOUT_SECS`) — nada fica `PENDING` para sempre:
  o cockpit mostra o erro em toast e a faixa falhada ganha pill
  `❌ FAILED`. No Android, a ponte JNI inicializa o log para o
  logcat (tag `lacraia`) e o oxipipe grava o cache no `filesDir`.
  Contrato em `docs/architecture.md` §5.1.
- Publicação unificada (ticket #98): a versão de publicação de todos os
  artefatos sai de `scripts/resolve-publish-version.sh` (fonte única) —
  o `VERSION` já pré-release `-dev` é usado verbatim, sem o sufixo
  `-dev` duplicado que o `deploy-banca` concatenava e que a Pratilera
  exibia em `in.twolp.lacraia` — e o job `publish` monta o site da build
  atual sobrepondo os arquivos gerados pelo `deploy-apk` (artifact
  `site-generated`: `lacraia.apk`, `simbiotyka.apk`, `version.json`) ao
  bundle estático antes do upload, em vez de publicar o `site/` do
  checkout sozinho. Suítes de contrato
  `tests/test-resolve-publish-version.sh` e `tests/test-site-bundle.sh`
  no job `test`. Spec permanente em `docs/publicacao-site-bundle.md`.
- Conformidade à versão canônica (ticket #104, regra gost#87): os APKs
  `:app` e `:simbiotyka` carimbam só do `VERSION` da raiz (sem override
  por propriedade Gradle ou variável de ambiente, sem valor padrão
  silencioso) e a CI confere os dois APKs contra o `VERSION` do commit
  no job `deploy-apk` (`scripts/check-apk-version.sh`, fail-fast com
  `ERR_VERSION_DIVERGENCE`), com suíte de contrato
  `tests/test-check-apk-version.sh` no job `test`. Spec permanente em
  `docs/versao-canonica-apk.md`. A terceira entrada da Pratilera
  (`in.twolp.lacraia`, versão de publicação do pacote) converge quando o
  ticket #98 corrigir o sufixo `-dev` duplicado dos metadados do
  `deploy-banca`.
- CI externa no GitHub, onda 2 (ticket #99): checks espelhados em
  `.github/workflows/ci.yml` (só o job `test`, sem segredos), imagens
  gost-ci referenciadas pelo GHCR nos dois workflows e publish/CD
  (Banca, APK/Pratilera, site, contêiner) exclusivo da Gambi. Contrato
  em `docs/ci-e-espelho-github.md`, travado por teste em
  `packages/lacraia-shared/tests/github_workflow_test.rs`; run verde
  49843184488 no Actions pós-merge do PR #100.
- Bump de versão (ticket #95): `VERSION` sincronizado pelo `cccp
  gen-version` para `0.2.0-dev.362+20261214.983d409` (com `Cargo.toml` e
  `tests/e2e/package.json`), destravando a atualização na Pratilera — o
  versionCode derivado do sufixo `-dev.NNN` estava congelado em 351
  desde 01/12 e o Droid-ify não oferecia o APK novo.
- Retomada após pausa desde 03/12/2026 (ticket #85): smoke de diagnóstico,
  remoção do fallback público da chave master (falha fechada), `GET
  /api/config` sem expor a chave, healthcheck do compose corrigido para
  `/health`, `AGENTS.md` versionado no lugar dos symlinks para
  `.antigravity/`, saneamento documental factual e `Cargo.lock` versionado.
- Standalone Android (ticket #91): bootstrap do core extraído para a lib
  (`start_core` compartilhado entre servidor, embarcado e JNI), crate
  `lacraia-jni` (cdylib), `CoreService` ForegroundService no `:app`
  subindo o core em `127.0.0.1:2011`, chave master gerada/injetada pelo
  app, oxipipe sem native-tls/OpenSSL (rustls) para cross-compilar.
- Resolver híbrido (ticket #87): oxipipe (cliente VisionOS) como tier
  principal no lugar do rustypipe, download direto do stream para
  `.webm`/`.m4a` sem ffmpeg nos dois tiers (fallback yt-dlp do servidor sem
  `-x`), cache com content-types de áudio corretos e legado `.opus`
  preservado.

# Changelog — La Craia

Histórico legível por humanos. Entradas anteriores a 2026-12-13 não foram
registradas aqui (o arquivo existia vazio); o histórico completo está nos
commits e tickets da Gambi. Não inventar retroativamente.

## Não lançado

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

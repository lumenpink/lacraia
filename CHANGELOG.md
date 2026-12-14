# Changelog — La Craia

Histórico legível por humanos. Entradas anteriores a 2026-12-13 não foram
registradas aqui (o arquivo existia vazio); o histórico completo está nos
commits e tickets da Gambi. Não inventar retroativamente.

## Não lançado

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

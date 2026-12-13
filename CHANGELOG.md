# Changelog — La Craia

Histórico legível por humanos. Entradas anteriores a 2026-12-13 não foram
registradas aqui (o arquivo existia vazio); o histórico completo está nos
commits e tickets da Gambi. Não inventar retroativamente.

## Não lançado

- Retomada após pausa desde 03/12/2026 (ticket #85): smoke de diagnóstico,
  remoção do fallback público da chave master (falha fechada), `GET
  /api/config` sem expor a chave, healthcheck do compose corrigido para
  `/health`, `AGENTS.md` versionado no lugar dos symlinks para
  `.antigravity/`, saneamento documental factual e `Cargo.lock` versionado.
- Resolver híbrido (ticket #87): oxipipe (cliente VisionOS) como tier
  principal no lugar do rustypipe, download direto do stream para
  `.webm`/`.m4a` sem ffmpeg nos dois tiers (fallback yt-dlp do servidor sem
  `-x`), cache com content-types de áudio corretos e legado `.opus`
  preservado.

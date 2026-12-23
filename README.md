# La Craia

[![CCCP Compliant](https://img.shields.io/badge/CCCP-compliant-blue.svg)](https://cccp.2lp.in)
[![License: GPL-3.0](https://img.shields.io/badge/License-GPLv3-yellow.svg)](LICENSE)
[![Normative Standard: GOST](https://img.shields.io/badge/GOST-SPEC--01-ff0055.svg)](SPEC.md)
[![Docs](https://img.shields.io/badge/docs-lacraia.2lp.in-green.svg)](https://lacraia.2lp.in)

> **Paredão de Som Livre, Rádio Viva no Talo & Letras no Ritmo da Batida**

A **La Craia** é um manifesto sonoro de rua: rádio comunitária infinita, paredão de som livre e o aplicativo flutuante Simbiótyka que projeta as letras no compasso exato da música sobre qualquer tela. Feito pra tocar sem parar no Linux desktop, no servidor de casa, nos paredões de som, na van, nas viagens de estrada e no celular.

---

## Technical Specification & GOST Conformance

This repository conforms to the **GOST (General Open Source Standard)**, Kollontai/Lilya 2.2.0 profile (compiled in `.gost/GOST.md`). Complete normative architectural contracts, SQLite data models, WebAudio visualizer mechanics, RBAC multi-cabin security, and testing strategies are defined in:

👉 **[SPEC-01: La Craia Technical Specification (SPEC.md)](SPEC.md)**

---

## The Patron: Lacraia (1977–2011)

<p align="center">
  <img src="docs/assets/lacraia-halftone.jpg" alt="Lacraia · Patrona do Paredão" width="360" />
</p>

**La Craia** is named in homage to **Lacraia** (1977–2011), an iconic Brazilian dancer, performer, electronic music DJ, and proud black travesti who emerged from Rio de Janeiro's periphery (favela do Arará) to become a transformative cultural phenomenon in Brazilian funk carioca.

Alongside MC Serginho in the early 2000s, Lacraia electrified national stages and mainstream television with explosive anthems such as *"Vai Lacraia"* and *"Éguinha Pocotó"*. Her radical stage presence—marked by high-speed acrobatic choreography, aerial splits, vibrant neon satin, and uncontainable joy—shattered social and cultural barriers in an era of deep prejudice, claiming visibility and dignity for travestis and LGBTQIA+ communities across Brazil.

Far from accepting sanitization or conforming to commercial expectations, she weaponized performance and humor as pure freedom. In her later years, she sustained this underground energy as a resident electronic music DJ in Rio and São Paulo nightclubs.

### Por Que La Craia?

Nosso ecossistema musical herda a energia de Lacraia:
- **Autonomia & Periferia:** Fora dos cercados dos algoritmos comerciais, construído da rua pro mundo como um paredão de som comunitário.
- **Alegria Radical & Batida Rápida:** Sem engasgo, sem travamento, tocando música no talo com resposta imediata.
- **Música Livre:** Independente, descentralizada e feita pras pessoas e pra festa.

---

## Workspace Structure

The project is structured as a monorepo across Rust crates and a native Android micro-application:

```
lacraia/
├── SPEC.md                # Normative Technical Specification (GOST SPEC-01)
├── packages/
│   ├── lacraia-shared/    # Shared models, LRC parser, fuzzy validator, WS protocol (Rust)
│   ├── lacraia-core/      # Backend service: Axum, SQLite, yt-dlp, Last.fm, WS hub (Rust)
│   ├── lacraia-app/       # Universal player, soundwall & cabin console in Dioxus (Linux Native & Web/PWA)
│   └── lacraia-android/   # Native Android workspace: :app (Player) & :simbiotyka (Floating Lyric HUD)
├── docs/                  # Design system, identity manual and release roadmaps
├── site/                  # Static documentation site deployed to Cloudflare Workers
├── tests/e2e/             # Automated headless Playwright E2E test suite (7 scenarios)
├── serve.sh               # Local preview HTTP server for site/
└── wrangler.jsonc         # Cloudflare Workers configuration for lacraia.2lp.in
```

---

## Development & Conventional Commits

This repository enforces the **CCCP (Conventional Commits Compliance Program)**:

```bash
# Check repository and version status
cccp status

# Lint commit history
cccp lint

# Local preview of the documentation
./serve.sh --port 8080
```

### Building & Testing

```bash
# Testes do motor (sem dependências de sistema)
cargo test -p lacraia-shared -p lacraia-core

# Workspace completo (exige GTK/WebKit p/ o Dioxus desktop)
cargo test --workspace

# Lint Rust crates
cargo clippy --workspace

# Run exhaustive Playwright E2E suite (18 comprehensive UI, audio, lookahead, and non-stop scenarios)
node tests/e2e/run_tests.js

# Build de release com LTO fat, strip e otimização de tamanho
cargo build --release --workspace

# Compilação estática universal (static-pie) contra musl libc
cargo build --release --workspace --target x86_64-unknown-linux-musl
```

### Running Services

```bash
# Start backend daemon (default port: 8080)
cargo run -p lacraia-core

# Start backend on a custom port and directories with master key
PORT=8081 LACRAIA_MASTER_KEY=my_master_key LACRAIA_CACHE_DIR=/var/cache/la-craia LACRAIA_DB_PATH=./lacraia.sqlite cargo run -p lacraia-core
```

### Automated Cockpit Demo

```bash
# Launch backend daemon, seed SQLite database, and probe health endpoints
./demo.sh

# Specify custom starting port and automatically open browser
./demo.sh --port 8090 --open
```

---

## Continuous Integration & Deployment

Documentation and static assets are automatically published to Cloudflare Workers at [lacraia.2lp.in](https://lacraia.2lp.in) upon push to `main` via GitHub Actions (`.github/workflows/ci.yml`), with delivery dispatched by Gossnab/Kombinat — see `docs/ci-e-espelho-github.md`.

---

## 📄 Licença

Este projeto é software livre desenvolvido em conformidade com a norma técnica [GOST (perfil Kollontai/Lilya 2.2.0)](.gost/GOST.md) e licenciado sob a [GNU General Public License v3.0](LICENSE) (GPL-3.0-or-later).

| Componente | Licença | Arquivo |
| :--- | :--- | :--- |
| **Código-fonte e binários** | GPL-3.0-or-later | [LICENSE](LICENSE) |
| **Logotipos e marcas** | CC-BY-ND-4.0 | [LICENSE-LOGO](LICENSE-LOGO) |
| **Mídias e documentação** | CC-BY-SA-4.0 | [LICENSE-MEDIA](LICENSE-MEDIA) |

---

Feito com amor travesti por [Lumen Pink](https://lumen.pink).

# AGENTS.md — La Craia

Contexto de agente versionado no repositório. Não depende de ferramenta
específica (Antigravity ou outra): quem clona recebe estas diretrizes.

## O que é

A La Craia é um paredão digital autônomo / rádio contínua por afinidade
acústica, com HUD de letras sincronizadas (Simbiótyka), em homenagem à
Lacraia. Trate sempre no feminino: "a La Craia", "da La Craia", "na La Craia".

## Decisões vigentes (Lumen, 2026-12-13)

- **Uso principal: standalone no celular.** O core e o server devem ser
  basicamente o mesmo código rodando em cada modo (embarcado no aparelho ou
  daemon em servidor), sem forks de lógica.
- **Nada funciona de ponta a ponta hoje** — esse é o maior problema conhecido.
  Não presuma que uma frente funciona porque compila ou porque o CI passou;
  verifique o caminho completo (UI → API → core → áudio) antes de afirmar.
- **Modo paredão** é diferencial histórico da proposta e deve ser mantido,
  mas é secundário no momento; retomada depois do standalone.
- Não reabrir daemon + Dioxus + Android ao mesmo tempo. Uma frente por vez,
  ticket atômico, passo pequeno e verificável.

## Mapa real do código (não confie só na SPEC)

- `packages/lacraia-core` — motor Rust (Axum + Tokio + rusqlite): daemon,
  fila lookahead, similaridade, resolver de áudio, cabines, micro-relay
  WebSocket. É lib + binário `lacraia`; **não** há crate `lacraia-server`,
  cdylib/JNI nem feature `cli-fallback` (isso é desenho futuro na SPEC).
- `packages/lacraia-shared` — modelos, parser LRC, fuzzy, protocolo WS.
- `packages/lacraia-app` — console Dioxus (desktop/web). O `embedded_core`
  existe, mas hoje só é exercitado por teste; o app não sobe o core sozinho.
- `packages/lacraia-android` — Kotlin: `:app` é WebView dos assets de
  `site/app` (sem core embarcado ainda); `:simbiotyka` é o HUD de letras.
- `site/` — portal + cockpit web em `/app`, publicado em lacraia.2lp.in.
  Em `file:` o cockpit aponta a API para `http://localhost:2011`.

## Processo

- Forja: Gambi (`https://gambi.2lp.in/lumen/lacraia`), GOST perfil Lilya,
  `cccp` para o ciclo DD-TDD (ticket antes de codificar, branch do ticket,
  PR para revisão; sem push direto na `main` sem aprovação explícita).
- Crates da Lumen são publicadas só no registro local da Gambi, nunca no
  crates.io oficial.
- Python só em build-time para geração de assets, nunca em runtime/produção.
- Terminologia colaborativa: nada de master/slave (primary/replica) nem
  termos de hierarquia/opressão em código novo. (A "chave master" existente
  é nome legado da API; não expandir o uso.)

## Segurança

- **Nenhum segredo com valor padrão no código, compose ou docs.** Sem
  `LACRAIA_MASTER_KEY` definida, o comportamento é falha fechada ou chave
  aleatória gerada e persistida localmente — nunca um valor conhecido.
- `GET /api/config` não expõe a chave master.
- Produção (stacks nos obis, `tulipa-infra`) não é alterada por agente:
  só leitura e tickets, salvo aprovação explícita da Lumen por ação.

## Verificação

- `cargo test -p lacraia-shared -p lacraia-core` roda sem dependências de
  sistema; o workspace completo inclui o Dioxus desktop e exige GTK/WebKit
  (gdk-3.0) na máquina.
- Healthcheck do daemon: `GET /health` (não `/api/health`).
- Antes de afirmar que algo funciona, suba o daemon e bata nas rotas.

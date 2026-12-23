# CI no GitHub e entrega em casa

Contrato permanente de como a CI/CD da La Craia roda. Reescrito no
ticket #115 (migração completa pro GitHub), absorvendo o #107
(remoção do workflow da forja). Antes dele, este contrato era o do
ticket #99 (GitHub só espelho de checks); esse desenho acabou.

## Quem faz o quê

- **Gambi** (`gambi.2lp.in/lumen/lacraia`) segue canônica pra tickets,
  PRs, merge e ciclo cccp. Issues e PRs vivem lá.
- **GitHub** (`github.com/lumenpink/lacraia`) é o espelho público e o
  **único executor de CI/CD**: checks, builds, publicação e notify
  rodam todos no GitHub Actions, neste repo, pelo workflow único
  `.github/workflows/ci.yml`.
- **Casa só entrega**: quem despacha e entrega é o Gossnab/Kombinat,
  a partir do notify `ci_ready` (contrato do gossnab, §4.2.1/§4.2.2
  de `docs/api-and-contracts.md` do repo gossnab). Nenhum job deste
  workflow faz deploy direto: sem wrangler, sem watchtower, sem SSH
  de CD, sem dispatch manual pra outra esteira (travado por
  `tests/audit_cd_workflow.sh`).
- `.forgejo/workflows/` **não existe mais** (#107, absorvido pelo
  #115): o Actions da Gambi está desligado neste repo e nenhum job
  roda no runner local — nem como publicador.

## O workflow único

`.github/workflows/ci.yml`, com guarda
`if: github.server_url == 'https://github.com'` em todos os jobs (se
outra forja ler o arquivo pelo fallback, tudo pula). Jobs:

- `test` — checks: fmt, clippy (zero warnings), testes do workspace,
  auditoria do workflow de CD (`tests/audit_cd_workflow.sh`), suítes
  de contrato da publicação (`tests/test-check-apk-version.sh`,
  `tests/test-resolve-publish-version.sh`, `tests/test-site-bundle.sh`)
  e auditoria cccp condicional. Imagem hermética
  `ghcr.io/lumenpink/gost-ci-cross:latest`.
- `deploy-banca` — build multiarch dos binários (musl amd64/arm64,
  windows gnu) e empacotamento pra Banca, sob a versão de publicação
  resolvida por `scripts/resolve-publish-version.sh` (spec em
  `docs/publicacao-site-bundle.md`). Só em `main`/tags. Imagem
  `gost-ci-cross`.
- `deploy-apk` — build dos APKs `:app` e `:simbiotyka` com o core
  nativo embarcado (`scripts/build-native-android.sh` +
  `gradlew assembleRelease`), prova do `liblacraia_jni.so` dentro do
  APK e check de versão canônica (`scripts/check-apk-version.sh`,
  spec em `docs/versao-canonica-apk.md`). Roda também em PR (prova
  antes do merge, #91). Imagem `ghcr.io/lumenpink/gost-ci-android:latest`.
  Sem keystore da fábrica no GitHub: o job gera a keystore de debug
  descartável (identidade pública padrão do Android) que o fallback
  do `signingConfig` dos módulos espera — sem ela o `packageRelease`
  morre sem `storeFile`. O APK sai com essa assinatura descartável;
  **quem assina de release é o Kombinat, na entrega**
  (kombinat#75), como no Lauda e no Mocambo.
- `publish` — só em push pra `main`/tags, depois de `deploy-banca` e
  `deploy-apk` verdes. Publica site, APKs e pacotes da Banca
  **atomicamente sob a mesma versão** (`needs.deploy-banca.outputs.version`)
  nos Generic Packages da Gambi via `cccp package upload` — é de lá
  que o `kn delivery` lê cada frente do `.gost/delivery.toml`
  (binaries → Banca, mobile → Pratilera, sites → Cloudflare Pages).
  Emite os descritores dos artefatos (apk/binary, com `sha256`) pro
  job `notify`.
- `version-bump` — só em push pra `main`. Calcula a próxima versão com
  `cccp gen-version -f dev -w` e devolve à `main` por PR curto na
  forja (rota do gost#85), mergeado pelo próprio job depois de ler o
  veredito `success` do run do GitHub pro head exato da branch de
  bump; a mensagem do merge carrega `[skip ci]` e fecha o laço.
  Sem este job, o `VERSION` estagna e o segundo publish republicaria
  conteúdo diferente sob a mesma versão (proibido, gost#87).
- `notify` — fase final canônica (molde do gossnab#112): monta o
  manifesto `ci-manifest.json` (`repo`, `sha`, `artifacts`) dos
  descritores do `publish`, publica o **mesmo** arquivo na release
  fixa `latest` do GitHub (URL padronizada de recuperação:
  `releases/latest/download/ci-manifest.json`) e só então envia um
  único `POST` pro Gossnab com `X-GitHub-Event: ci_ready`,
  autenticado pelo **token OIDC efêmero do próprio run**
  (`permissions: id-token: write`; audiência e endereço pelas
  variáveis do repo). Sem segredo de notify. O Gossnab despacha
  exatamente um `kn delivery --app lacraia --channel dev
  --version <versão da entrega>` por (repo, SHA).
- `build-container` — só o build da imagem (`docker build`), como
  prova de que o `Dockerfile` segue íntegro. **Nenhum push de imagem
  neste workflow**: o destino da imagem do serviço (`[services]` do
  delivery.toml) muda pro GHCR pela frente do tulipa-infra#332
  (composes pras imagens do GHCR); até lá, a frente de serviços segue
  no contrato atual e este job é só portão de build (molde do
  Mocambo).

## Desacoplamento (clonável e verde fora da fábrica)

Endereço de infra nenhum está hardcoded no workflow: tudo vem de
**variáveis do repo** no GitHub ou do contexto do próprio repo
(`github.repository`, `github.sha`). Passo ou job que depende de
variável não configurada **pula como verde** (skip ≠ falha): um clone
sem a fábrica roda a esteira inteira verde, sem publicar nem
notificar nada.

Provisionamento esperado no repo do GitHub (Settings → Secrets and
variables → Actions), feito uma vez pela Lumen — o token da Blau não
tem acesso a essa API (403):

- Variáveis: `FORGE_URL` (`https://gambi.2lp.in`), `FORGE_REPO`
  (`lumen/lacraia`), `GOSSNAB_URL` (`https://gossnab.2lp.in`),
  `GOSSNAB_AUDIENCE` (`gossnab.2lp.in`).
- Segredos, **um por função** (decisão da Lumen, 2026-12-23,
  lacraia#115 — nada de token combinado com escopos somados):
  - `GAMBI_REPO_TOKEN` — token de escopo de repositório
    (`gambi-lumen-repo`). Só o job `version-bump` usa: é ele que
    empurra a branch de bump e abre/mergeia o PR na forja.
  - `GAMBI_PACKAGES_TOKEN` — token de escopo de pacotes
    (`gambi-lumen-packages`). Só o job `publish` usa, exposto ao
    passo como `FORGEJO_TOKEN`: é a variável de provedor que o
    `cccp package upload` aceita ao resolver o token da forja.
  - O notify é OIDC, sem segredo. Não existe mais segredo único
    compartilhado entre jobs.

Comportamento sem o provisionamento: `publish` e `version-bump`
pulam como verde (nada é publicado nem bumpado) e o `notify` nem é
agendado (a condição dele exige as variáveis do Gossnab). Ou seja:
**run verde sem entrega é o sintoma de variável faltando** — conferir
o provisionamento antes de estranhar a Pratilera parada.

## Regras herdadas que seguem valendo

- **Hermeticidade**: nenhum passo instala ferramenta em runtime. O
  que faltar se resolve na imagem do runner (repo `lumen/gost-ci`),
  nunca no workflow.
- Em job de contêiner, após o checkout, registrar
  `git config --global --add safe.directory "$GITHUB_WORKSPACE"`: o
  registro do checkout vale só pra HOME temporária dele (dubious
  ownership).
- A config do registro cargo da Gambi (leitura anônima,
  `auth-required: false`) é gravada em `$HOME/.cargo` **e** em
  `$CARGO_HOME`: em job de contêiner o GitHub força
  `HOME=/github/home`, mas as imagens fixam `CARGO_HOME=/root/.cargo`
  (armadilha do quati#26). A dependência git `oxipipe` é pública e
  resolve sem credencial.
- Nada do par `no_proxy`/`NO_PROXY` no mesmo mapa `env`: o compilador
  de workflows do GitHub trata chaves de `env` sem distinguir caixa e
  rejeita o arquivo inteiro com as duas juntas. Só o `no_proxy`
  minúsculo.
- Versão de publicação = `VERSION` do commit, resolvida pela fonte
  única `scripts/resolve-publish-version.sh` (nada de concatenar
  sufixo `-dev` sobre versão já pré-release — defeito do #98).
  `versionCode` = contador `-dev.<N>` do `VERSION` (regra do
  gost#101: contagem de commits da `main` desde a última tag, via
  `cccp gen-version`).

## A cadeia de entrega, ponta a ponta

1. Merge na Gambi → push mirror leva a `main` pro GitHub.
2. Run do workflow no GitHub: checks → builds → `publish` sob a
   versão canônica → `version-bump` em paralelo à entrega.
3. `notify` publica o manifesto na release `latest` e avisa o
   Gossnab (`ci_ready`, OIDC).
4. Gossnab valida (assinatura, audiência, vínculo repo/SHA/workflow,
   `event_name=push`) e despacha um `kn delivery` por (repo, SHA).
5. Kombinat executa as frentes do `.gost/delivery.toml` lendo os
   artefatos dos Generic Packages da Gambi: binários pra Banca, APK
   assinado com a chave da fábrica pra Pratilera (índice
   `index-v1.json` regenerado), site pro Cloudflare Pages, stack de
   serviço no nó declarado.
6. **A prova é na ponta**: `in.twolp.lacraia.app` no índice da
   Pratilera (`https://pratilera.2lp.in/index-v1.json`) com
   `versionCode` novo e a versão oferecida no Droid-ify. Publish
   verde sozinho não é entrega.
7. Notify perdido não é entrega perdida: o Gossnab recupera o
   manifesto pela URL padronizada da release `latest` e aplica a
   mesma decisão, sem duplicar despacho.

# CI e espelho no GitHub

Contrato permanente de como a CI da La Craia se divide entre as duas
forjas. Introduzido no ticket #99 (migração de CI externa, onda 2).

## Canônica

A forja canônica é a Gambi (`gambi.2lp.in/lumen/lacraia`): tickets, PRs,
ciclo cccp e releases nascem e fecham lá. O GitHub
(`github.com/lumenpink/lacraia`) é espelho público (vitrine) e runner
externo de checks, alimentado por push mirror da Gambi (conferido
sincronizado em 2026-12-16, main em `8d1c134` nos dois lados).

A virada de canônica pro GitHub é decisão separada, fora deste contrato:
enquanto ela não for tomada, issues e PRs vivem na Gambi.

## Workflows

- `.forgejo/workflows/ci.yml` — workflow canônico da Gambi. Jobs:
  - `test` — checks: fmt, clippy (zero warnings), testes do workspace,
    auditoria do workflow de CD (`tests/audit_cd_workflow.sh`) e
    auditoria cccp condicional. Roda na imagem hermética
    `ghcr.io/lumenpink/gost-ci-cross:latest`.
  - `deploy-banca`, `deploy-apk`, `publish` e `build-and-deploy-docker`
    — build e publish/CD (Banca, APKs pra Pratilera, site, imagem de
    contêiner). São publish/CD interno, com segredos da forja, e
    continuam **exclusivos** deste arquivo. As imagens herméticas deles
    também vêm do GHCR público, na mesma tag: `gost-ci-cross:latest`
    (banca/publish) e `gost-ci-android:latest` (APK).
- `.github/workflows/ci.yml` — espelho de checks pro GitHub Actions.
  Contém **somente** o job `test`, equivalente ao canônico (mesmos
  comandos, mesma ordem), na mesma imagem
  `ghcr.io/lumenpink/gost-ci-cross:latest`, sem segredos:
  - o passo do registro cargo grava a config do registro gambi **sem
    token** (leitura anônima, `auth-required: false`; lacraia#89) em
    `$HOME/.cargo` **e** em `$CARGO_HOME` — em job de contêiner o GitHub
    força `HOME=/github/home`, mas a imagem fixa
    `CARGO_HOME=/root/.cargo`, e gravar num lugar só quebra a resolução
    do registro (armadilha do quati#26);
  - a dependência git `oxipipe` do lacraia-core é pública no GitHub
    (rev pinada) e resolve sem credencial;
  - o job tem a guarda `if: github.server_url == 'https://github.com'`:
    se a Forgejo ler este arquivo pelo fallback, o job é pulado;
  - após o checkout, o passo de `safe.directory` registra
    `$GITHUB_WORKSPACE`: em job de contêiner, o registro que o checkout
    faz vale só pra HOME temporária dele, e sem registrar de novo o git
    do contêiner recusa o workspace por *dubious ownership*.

Nenhum dos workflows declara o par `no_proxy`/`NO_PROXY` no mesmo mapa
`env` do espelho do GitHub: o compilador de workflows do GitHub trata
chaves de `env` sem distinguir caixa e rejeita o arquivo inteiro com as
duas juntas. (No canônico o par pode ficar, se um dia existir.)

O Actions do espelho precisa estar habilitado no GitHub (repo criado
por push mirror nasce com Actions desabilitado; habilitado via API em
2026-12-16, no ticket #99).

## Regra de sincronia

Quem muda o job de checks muda os dois arquivos no mesmo ciclo,
mantendo comandos e ordem idênticos. O teste
`packages/lacraia-shared/tests/github_workflow_test.rs` trava a
equivalência, a guarda, a ausência de segredos, de publish/CD e de host
interno de imagem no workflow do GitHub, e o host GHCR das imagens
gost-ci no canônico.

# Publicação: site-bundle e versão de publicação — La Craia

Spec permanente da perna de publicação da CI (jobs `deploy-banca`,
`deploy-apk` e `publish` de `.github/workflows/ci.yml` — workflow
único desde o lacraia#115; o contrato de esteira vive em
`docs/ci-e-espelho-github.md`), aplicada por lacraia#98. Complementa `docs/versao-canonica-apk.md` (lacraia#104):
lá o carimbo **dentro** dos artefatos; aqui, a versão **de publicação**
e a montagem do pacote do site.

## As regras

1. **Versão de publicação é a canônica do commit (gost#87).** Todos os
   artefatos de um run — APKs, pacotes da Banca e o pacote do site —
   são publicados sob uma única versão: a que o cccp calcula e que está
   no `VERSION` da raiz naquele commit. Nenhum job inventa sufixo,
   deriva de data ou concatena metadado por conta própria.
2. **Sem sufixo `-dev` duplicado.** Se o `VERSION` já está em formato
   pré-release `-dev.<N>+<DATA>.<SHA>`, ele é usado **verbatim** como
   versão de publicação. Concatenar outro `-dev.<DATA>.<SHA>` sobre ele
   gera uma versão que não existe em nenhum artefato — foi o que a
   Pratilera exibiu na entrada `in.twolp.lacraia`
   (`0.2.0-dev.362+20261214.983d409-dev.20261214.8d1c134`).
3. **Site publicado é o site da build atual.** O pacote do site
   (`site.tar.gz` no Generic Packages) contém, além do site estático do
   repo, os arquivos **gerados pela build daquele commit**:
   `lacraia.apk`, `simbiotyka.apk` e `version.json` produzidos pelo job
   `deploy-apk`. Publicar o `site/` do checkout sozinho entrega
   `version.json` velho versionado e nenhum APK
   (`lacraia.2lp.in/lacraia.apk` respondia 404).
4. **Fail-fast na borda (GOST §2.3).** A resolução da versão e a fiação
   dos artifacts têm suíte de contrato na CI; divergência é vermelho no
   job `test`, antes do merge — não surpresa depois da publicação.

## Como se aplica neste repo

### Resolução da versão de publicação

- `scripts/resolve-publish-version.sh` é a fonte única e executável da
  resolução. Uso:
  `resolve-publish-version.sh <VERSION_BRUTA> <REF> [DATA] [HASH]`
  imprime linhas `chave=valor` (`version`, `channel`, `is_stable`)
  prontas para o `$GITHUB_OUTPUT`:
  - `REF` de tag (`refs/tags/v*`): `version` é a tag sem o `v`,
    `channel=stable`, `is_stable=true`.
  - `VERSION` já pré-release (`-dev.`): `version` é o `VERSION`
    **verbatim**, `channel=nightly`, `is_stable=false`.
  - `VERSION` pelado (sem pré-release) fora de tag: mantém o sufixo
    nightly histórico `-dev.<DATA>.<HASH>` — é o único caso em que algo
    é acrescentado, e só porque ainda não há pré-release para duplicar;
    publicar o `VERSION` pelado colidiria com a release estável de
    mesmo número (gost#87: conteúdo diferente sob a mesma versão é
    proibido). `DATA`/`HASH` são parâmetros para a suíte de contrato
    ser determinística; na CI, caem para `date -u +%Y%m%d` e
    `git rev-parse --short HEAD`.
- O job `deploy-banca` (passo "Determine Version & Release Metadata")
  lê o `VERSION` e delega ao script; o `version` resultante sai como
  output do job e o job `publish` publica **tudo** sob ele.
- O job `deploy-apk` já usa o `VERSION` verbatim no seu `version.json`;
  nada muda nele quanto à versão.

### Montagem do site no publish

- O job `deploy-apk`, depois de coletar, assinar e conferir os APKs,
  sobe o artifact **`site-generated`** com `site/lacraia.apk`,
  `site/simbiotyka.apk` e `site/version.json` da build.
- O job `deploy-banca` segue subindo o **`site-bundle`** com o `site/`
  estático do checkout.
- O job `publish` baixa o `site-bundle` para `site/` e, **em seguida**,
  o `site-generated` para o mesmo `site/` — os arquivos gerados
  sobrepõem o bundle estático — e só então roda
  `cccp package upload site --version "$VERSION"`. O pacote publicado
  carrega o site completo da build atual, sob a versão canônica.

### Suítes de contrato

- `tests/test-resolve-publish-version.sh` — comportamento do resolvedor
  (tag, `-dev` verbatim sem duplicação, pelado com sufixo histórico) e
  fiação: `deploy-banca` delega ao script e `publish` consome o output
  do `deploy-banca`.
- `tests/test-site-bundle.sh` — fiação dos artifacts: `deploy-apk` sobe
  `site-generated` com os três arquivos; `publish` baixa `site-bundle`
  e depois `site-generated` sobre `site/`, antes do upload do site.
- As duas rodam no job `test` da CI, ao lado de
  `tests/test-check-apk-version.sh` (lacraia#104).

## Fronteiras

- O carimbo interno dos APKs e o check da CI são do lacraia#104; esta
  spec não os altera.
- A regeneração do índice da Pratilera a partir dos pacotes publicados
  é da entrega (Kombinat); esta spec cobre até a publicação dos pacotes
  com a versão e o conteúdo certos.

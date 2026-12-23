# Versão canônica dos APKs — La Craia

Spec permanente da conformidade da La Craia à regra de versão canônica
(gost#87), aplicada por lacraia#104. Vale para os artefatos Android
distribuídos deste repo.

## A regra

1. **Carimbo único.** Todo APK distribuído carrega exatamente a versão
   canônica do commit de onde foi construído — a que o cccp calcula e
   que está no `VERSION` da raiz naquele commit. Não existe segunda
   versão: nem a embutida no APK, nem a do índice, nem a da vitrine
   divergem dela.
2. **versionCode derivado e monotônico.** Deriva da versão canônica:
   havendo trecho `-dev.<N>`, o versionCode é `N`; em versão estável
   `X.Y.Z`, é `X*10000 + Y*100 + Z`. Nunca é reutilizado, nunca vem de
   data, hash ou variável de ambiente.
3. **Versão é identidade, não rótulo.** É proibido republicar conteúdo
   diferente sob a mesma versão. Mudou o conteúdo, muda a versão.
4. **Fail-fast na borda.** A CI confere APK × `VERSION` do commit e
   falha se divergir (GOST §2.3: diagnóstico com código `ERR_*`, sem
   fallback silencioso).

## Como se aplica neste repo

- Os módulos Gradle `:app` (`in.twolp.lacraia.app`) e `:simbiotyka`
  (`in.twolp.lacraia.simbiotyka`) leem o `VERSION` da raiz no
  `build.gradle.kts` e derivam `versionName` (o `VERSION` exato) e
  `versionCode` (regra acima). Não há override por propriedade Gradle
  (`-PversionName`/`-PversionCode`) nem por variável de ambiente
  (`VERSION_NAME`/`VERSION_CODE`): o `VERSION` é a fonte única. Se o
  arquivo estiver ausente ou vazio, o build **falha** — nada de valor
  padrão silencioso.
- `scripts/check-apk-version.sh` é a fonte executável da conferência:
  - `check-apk-version.sh [--version-file PATH] --version-code` imprime
    o versionCode derivado do `VERSION`.
  - `check-apk-version.sh [--version-file PATH] <apk> <pacote>` lê o
    badging do APK via `aapt dump badging` e exige pacote,
    `versionName` e `versionCode` idênticos ao canônico. Divergência
    aborta com `ERR_VERSION_DIVERGENCE`; `VERSION` ausente/vazio,
    `ERR_VERSION_FILE_MISSING`; sem contador derivável,
    `ERR_VERSION_CODE_UNDEFINED`; sem `aapt` no ambiente,
    `ERR_AAPT_AUSENTE` (a ferramenta é da imagem do runner — nada de
    instalar em runtime no workflow).
- A CI (`.github/workflows/ci.yml`, workflow único desde o
  lacraia#115) roda o check no job `deploy-apk`,
  depois de coletar e assinar os APKs, sobre `dist/lacraia.apk`
  (`in.twolp.lacraia.app`) e `dist/simbiotyka.apk`
  (`in.twolp.lacraia.simbiotyka`). O job roda também em PR: o vermelho
  aparece antes do merge, não depois da publicação.
- A suíte de contrato `tests/test-check-apk-version.sh` exercita o
  script com dublê determinístico de `aapt` e roda no job `test` da CI.

## Identidade de pacote no delivery (lacraia#112)

O `app_id` da frente `[mobile]` do `.gost/delivery.toml` é a chave sob a
qual o delivery (Kombinat) publica a La Craia no índice da Pratilera.
Ele **tem de ser idêntico** ao `applicationId` do módulo `:app` em
`packages/lacraia-android/app/build.gradle.kts`:
`in.twolp.lacraia.app` (decisão da Lumen, 2026-12-21).

Divergência entre os dois cria no índice uma entrada cujo id não é o
package do binário — foi o que aconteceu quando o lacraia#82 padronizou
o `app_id` para `in.twolp.lacraia` sem conferir o `applicationId`: o
índice ganhou a entrada órfã `in.twolp.lacraia` apontando para o APK
`.app`. A guarda é mecânica: `distribution_test.rs`
(`test_delivery_app_id_matches_android_application_id`) lê os dois
arquivos e falha se divergirem. Mutação dirigida na estreia da guarda
(lacraia#112): reverter o `app_id` para `in.twolp.lacraia` derruba o
teste; com o valor correto, volta a verde.

## Fronteira com o lacraia#98

A Pratilera tem três entradas para a La Craia sobre dois arquivos APK:
`in.twolp.lacraia.app` e `in.twolp.lacraia.simbiotyka` (badging dos
APKs, cobertos por esta spec) e `in.twolp.lacraia` (versão do pacote
genérico sob a qual o job `publish` sobe os artefatos, derivada dos
metadados do job `deploy-banca`). O sufixo `-dev` duplicado nessa
terceira entrada é do lacraia#98 — este documento não o conserta; com o
#98 pousado, a versão de publicação passa a ser a canônica e as três
entradas convergem.

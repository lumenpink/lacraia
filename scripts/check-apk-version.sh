#!/usr/bin/env bash
# ==============================================================================
# La Craia — Check de versão canônica dos APKs (lacraia#104, gost#87)
# Spec permanente: docs/versao-canonica-apk.md
#
# Fonte executável de duas operações:
#   check-apk-version.sh [--version-file PATH] --version-code
#       Imprime o versionCode derivado do VERSION: o contador dev do
#       trecho -dev.<N>; em versão estável X.Y.Z, X*10000+Y*100+Z.
#       Sem derivação possível, aborta com ERR_VERSION_CODE_UNDEFINED
#       (fail-fast, GOST §2.3: nada de fallback por data, hash ou
#       variável de ambiente).
#   check-apk-version.sh [--version-file PATH] <apk> <pacote>
#       Confere o APK gerado contra o VERSION do commit via
#       `aapt dump badging`: pacote igual ao esperado, versionName
#       idêntico ao VERSION e versionCode idêntico ao derivado.
#       Divergência aborta com ERR_VERSION_DIVERGENCE. Sem aapt, aborta
#       com ERR_AAPT_AUSENTE (na CI hermética a ferramenta é da imagem
#       do runner, nunca de um passo de instalação no workflow).
# ==============================================================================
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
SPEC="docs/versao-canonica-apk.md"

VERSION_FILE="$REPO_ROOT/VERSION"
MODE=""
APK=""
EXPECTED_PACKAGE=""

while [[ $# -gt 0 ]]; do
    case "$1" in
        --version-file)
            VERSION_FILE="$2"
            shift 2
            ;;
        --version-code)
            MODE="code"
            shift
            ;;
        -*)
            echo "ERR_VERSION_CHECK_USAGE: opcao desconhecida: $1 (ver $SPEC)" >&2
            exit 1
            ;;
        *)
            if [ -z "$APK" ]; then
                APK="$1"
            elif [ -z "$EXPECTED_PACKAGE" ]; then
                EXPECTED_PACKAGE="$1"
            else
                echo "ERR_VERSION_CHECK_USAGE: argumento excedente: $1 (ver $SPEC)" >&2
                exit 1
            fi
            MODE="check"
            shift
            ;;
    esac
done

if [ ! -s "$VERSION_FILE" ]; then
    echo "ERR_VERSION_FILE_MISSING: arquivo VERSION ausente ou vazio em $VERSION_FILE (ver $SPEC)" >&2
    exit 1
fi
APP_VERSION="$(tr -d '[:space:]' < "$VERSION_FILE")"

# Derivação canônica do versionCode (idêntica à dos build.gradle.kts).
if [[ "$APP_VERSION" =~ -dev\.([0-9]+) ]]; then
    VERSION_CODE="${BASH_REMATCH[1]}"
elif [[ "$APP_VERSION" =~ ^([0-9]+)\.([0-9]+)\.([0-9]+)$ ]]; then
    VERSION_CODE=$((10#${BASH_REMATCH[1]} * 10000 + 10#${BASH_REMATCH[2]} * 100 + 10#${BASH_REMATCH[3]}))
else
    echo "ERR_VERSION_CODE_UNDEFINED: VERSION '$APP_VERSION' sem contador -dev.<N> nem forma X.Y.Z; versionCode canonico indefinido (ver $SPEC)" >&2
    exit 1
fi

if [ "$MODE" = "code" ]; then
    echo "$VERSION_CODE"
    exit 0
fi

if [ "$MODE" != "check" ] || [ -z "$APK" ] || [ -z "$EXPECTED_PACKAGE" ]; then
    echo "ERR_VERSION_CHECK_USAGE: informe --version-code ou <apk> <pacote> (ver $SPEC)" >&2
    exit 1
fi

if [ ! -f "$APK" ]; then
    echo "ERR_VERSION_DIVERGENCE: APK nao encontrado em $APK" >&2
    exit 1
fi

# Localizar aapt (sem instalar nada: ferramenta do ambiente/imagem).
AAPT_CMD="${AAPT:-}"
if [ -z "$AAPT_CMD" ]; then
    AAPT_CMD="$(command -v aapt || true)"
fi
if [ -z "$AAPT_CMD" ] && [ -x "/opt/android-sdk/build-tools/34.0.0/aapt" ]; then
    AAPT_CMD="/opt/android-sdk/build-tools/34.0.0/aapt"
fi
if [ -z "$AAPT_CMD" ] && [ -n "${ANDROID_HOME:-}" ]; then
    AAPT_CANDIDATE="$(ls -1d "$ANDROID_HOME"/build-tools/*/aapt 2>/dev/null | sort -V | tail -n 1 || true)"
    if [ -n "$AAPT_CANDIDATE" ] && [ -x "$AAPT_CANDIDATE" ]; then
        AAPT_CMD="$AAPT_CANDIDATE"
    fi
fi
if [ -z "$AAPT_CMD" ]; then
    echo "ERR_AAPT_AUSENTE: aapt nao encontrado (PATH, /opt/android-sdk ou ANDROID_HOME/build-tools); a ferramenta pertence a imagem do runner (ver $SPEC)" >&2
    exit 1
fi

DUMP_OUT="$("$AAPT_CMD" dump badging "$APK" 2>/dev/null || true)"
PACKAGE_LINE="$(printf '%s\n' "$DUMP_OUT" | grep -m 1 '^package: ' || true)"
# Extrações ancoradas por campo: a linha real do aapt traz armadilhas de
# substring (compileSdkVersionCodename='14' contém "name='"; um sed
# guloso por "name='" captura o 14 — erro pego pela CI no PR #105).
APK_NAME="$(printf '%s' "$PACKAGE_LINE" | sed -n "s/^package: name='\([^']*\)'.*/\1/p")"
APK_CODE="$(printf '%s' "$PACKAGE_LINE" | sed -n "s/.* versionCode='\([^']*\)'.*/\1/p")"
APK_NAME_VERSION="$(printf '%s' "$PACKAGE_LINE" | sed -n "s/.* versionName='\([^']*\)'.*/\1/p")"

if [ "$APK_NAME" != "$EXPECTED_PACKAGE" ] || [ "$APK_NAME_VERSION" != "$APP_VERSION" ] || [ "$APK_CODE" != "$VERSION_CODE" ]; then
    echo "ERR_VERSION_DIVERGENCE: APK diverge do VERSION do commit: esperado pacote=$EXPECTED_PACKAGE versionName=$APP_VERSION versionCode=$VERSION_CODE; encontrado pacote=$APK_NAME versionName=$APK_NAME_VERSION versionCode=$APK_CODE (ver $SPEC)" >&2
    exit 1
fi

echo "✓ APK conforme a versao canonica: pacote=$EXPECTED_PACKAGE versionName=$APP_VERSION versionCode=$VERSION_CODE"

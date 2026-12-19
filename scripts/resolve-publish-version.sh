#!/usr/bin/env bash
# ==============================================================================
# Resolvedor da versão de publicação — La Craia (lacraia#98, gost#87)
# Especificação permanente: docs/publicacao-site-bundle.md
#
# Fonte única da resolução da versão sob a qual o job publish publica
# TODOS os artefatos (APKs, pacotes da Banca e pacote do site):
#
#   resolve-publish-version.sh <VERSION_BRUTA> <REF> [DATA] [HASH]
#
# Imprime linhas chave=valor (version, channel, is_stable) prontas para
# o $GITHUB_OUTPUT:
#   - REF de tag (refs/tags/v*): version é a tag sem o "v",
#     channel=stable, is_stable=true;
#   - VERSION já pré-release (-dev.<N>+<DATA>.<SHA>): version é o
#     VERSION VERBATIM, channel=nightly, is_stable=false — concatenar
#     outro -dev.<DATA>.<HASH> aqui foi o defeito do lacraia#98, que
#     publicou 0.2.0-dev.362+20261214.983d409-dev.20261214.8d1c134;
#   - VERSION pelado fora de tag: mantém o sufixo nightly histórico
#     -dev.<DATA>.<HASH> (único acréscimo: não há pré-release para
#     duplicar, e publicar o pelado colidiria com a release estável de
#     mesmo número — gost#87 proíbe conteúdo diferente sob a mesma
#     versão).
#
# DATA e HASH são parâmetros para a suíte de contrato ser
# determinística; omitidos, caem para a data UTC e o HEAD curto.
# Sem os dois argumentos obrigatórios: ERR_RESOLVE_USAGE, fail-fast.
# ==============================================================================
set -euo pipefail

if [ $# -lt 2 ] || [ -z "${1:-}" ] || [ -z "${2:-}" ]; then
    echo "ERR_RESOLVE_USAGE: uso: resolve-publish-version.sh <VERSION> <REF> [DATA] [HASH]" >&2
    exit 2
fi

RAW_VER="$1"
REF="$2"
DATE_TAG="${3:-$(date -u +%Y%m%d)}"
COMMIT_HASH="${4:-$(git rev-parse --short HEAD 2>/dev/null || echo unknown)}"

if [[ "$REF" == refs/tags/v* ]]; then
    echo "version=${REF#refs/tags/v}"
    echo "channel=stable"
    echo "is_stable=true"
elif [[ "$RAW_VER" == *-dev.* ]]; then
    echo "version=${RAW_VER}"
    echo "channel=nightly"
    echo "is_stable=false"
else
    echo "version=${RAW_VER}-dev.${DATE_TAG}.${COMMIT_HASH}"
    echo "channel=nightly"
    echo "is_stable=false"
fi

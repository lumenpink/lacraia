#!/usr/bin/env bash
# ==============================================================================
# Suíte de contrato da resolução da versão de publicação (lacraia#98, gost#87)
# Especificação permanente: docs/publicacao-site-bundle.md
#
# Exercita scripts/resolve-publish-version.sh (fonte única da resolução):
#   - VERSION já pré-release -dev sai VERBATIM (o caso publicado em
#     in.twolp.lacraia: 0.2.0-dev.362+20261214.983d409-dev.20261214.8d1c134
#     é a duplicação que esta suíte reprova);
#   - ref de tag v* usa a tag sem o "v", canal stable;
#   - VERSION pelado fora de tag mantém o sufixo nightly histórico
#     -dev.<DATA>.<HASH> (único acréscimo permitido: não há pré-release
#     para duplicar, e publicar o pelado colidiria com a release);
#   - argumentos ausentes abortam com ERR_RESOLVE_USAGE;
#   - fiação: o passo de metadados do deploy-banca delega ao script (sem
#     a concatenação NIGHTLY_VER inline) e o publish consome o output do
#     deploy-banca.
# ==============================================================================
set -uo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
RESOLVER="$REPO_ROOT/scripts/resolve-publish-version.sh"
WORKFLOW="$REPO_ROOT/.forgejo/workflows/ci.yml"

PASS=0
FAIL=0

ok() {
    PASS=$((PASS + 1))
    echo "ok - $1"
}

not_ok() {
    FAIL=$((FAIL + 1))
    echo "FALHA - $1" >&2
}

CANONICAL='0.2.0-dev.362+20261214.983d409'

# --- 1. Pré-release -dev sai verbatim (sem duplicação) -------------------------
OUT="$("$RESOLVER" "$CANONICAL" 'refs/heads/main' 20261219 abc1234 2>/dev/null)"
if printf '%s\n' "$OUT" | grep -qx "version=${CANONICAL}"; then
    ok "VERSION -dev publicado verbatim, sem sufixo duplicado"
else
    not_ok "VERSION -dev deveria sair verbatim (esperado 'version=${CANONICAL}', obtido: $(printf '%s' "$OUT" | tr '\n' ' '))"
fi

# --- 2. Canal e estabilidade do caso nightly ------------------------------------
if printf '%s\n' "$OUT" | grep -qx 'channel=nightly' && printf '%s\n' "$OUT" | grep -qx 'is_stable=false'; then
    ok "build de branch é nightly e não-estável"
else
    not_ok "build de branch deveria ser channel=nightly is_stable=false (obtido: $(printf '%s' "$OUT" | tr '\n' ' '))"
fi

# --- 3. Tag: versão é a tag sem o "v", canal stable -------------------------------
OUT="$("$RESOLVER" "$CANONICAL" 'refs/tags/v0.2.0' 20261219 abc1234 2>/dev/null)"
if printf '%s\n' "$OUT" | grep -qx 'version=0.2.0' && printf '%s\n' "$OUT" | grep -qx 'channel=stable' && printf '%s\n' "$OUT" | grep -qx 'is_stable=true'; then
    ok "tag v0.2.0 resolve version=0.2.0 channel=stable is_stable=true"
else
    not_ok "tag deveria resolver 0.2.0/stable/true (obtido: $(printf '%s' "$OUT" | tr '\n' ' '))"
fi

# --- 4. VERSION pelado: sufixo nightly histórico, sem colidir com a release -------
OUT="$("$RESOLVER" '0.2.0' 'refs/heads/main' 20261219 abc1234 2>/dev/null)"
if printf '%s\n' "$OUT" | grep -qx 'version=0.2.0-dev.20261219.abc1234'; then
    ok "VERSION pelado mantém o sufixo nightly -dev.<DATA>.<HASH>"
else
    not_ok "VERSION pelado deveria ganhar -dev.20261219.abc1234 (obtido: $(printf '%s' "$OUT" | tr '\n' ' '))"
fi

# --- 5. Fail-fast: argumentos ausentes ----------------------------------------------
OUT="$("$RESOLVER" 2>&1 >/dev/null)"
if [ -n "$OUT" ] && printf '%s' "$OUT" | grep -q 'ERR_RESOLVE_USAGE'; then
    ok "sem argumentos o resolvedor aborta com ERR_RESOLVE_USAGE"
else
    not_ok "sem argumentos deveria abortar com ERR_RESOLVE_USAGE (obtido: $OUT)"
fi

# --- 6. Fiação: deploy-banca delega ao resolvedor --------------------------------------
if grep -q 'resolve-publish-version.sh' "$WORKFLOW"; then
    ok "workflow invoca scripts/resolve-publish-version.sh"
else
    not_ok "workflow não invoca o resolvedor de versão de publicação"
fi

# --- 7. Fiação: a concatenação duplicadora saiu do workflow ------------------------------
if grep -q 'NIGHTLY_VER' "$WORKFLOW"; then
    not_ok "workflow ainda carrega a concatenação NIGHTLY_VER que duplicava o sufixo"
else
    ok "concatenação NIGHTLY_VER removida do workflow"
fi

# --- 8. Fiação: publish publica sob o output do deploy-banca ------------------------------
if grep -q 'VERSION: ${{ needs.deploy-banca.outputs.version }}' "$WORKFLOW"; then
    ok "publish consome needs.deploy-banca.outputs.version"
else
    not_ok "publish não consome o output de versão do deploy-banca"
fi

echo "== test-resolve-publish-version: $PASS ok, $FAIL falhas =="
[ "$FAIL" -eq 0 ]

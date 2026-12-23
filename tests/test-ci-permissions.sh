#!/bin/bash
set -eo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
WORKFLOWS_DIR="${ROOT_DIR}/.github/workflows"
CI_WORKFLOW="${WORKFLOWS_DIR}/ci.yml"

# Contrato novo (lacraia#115): a regra antiga deste script — nenhum
# 'permissions:' em workflow — era da era Forgejo (spec 56), que
# morreu com o workflow da forja (#107). No GitHub, permissions por
# job é o mecanismo de menor privilégio e o notify OIDC EXIGE
# 'id-token: write'. O que segue proibido:
#   - 'permissions:' no nível do arquivo (topo): privilégio tem que
#     ser declarado por job, nunca global;
#   - 'write-all' em qualquer nível.
# E o que é exigido: o ci.yml declara 'id-token: write' (notify
# ci_ready autenticado por OIDC, sem segredo — gossnab#119).

echo "=== [TEST] Auditoria de permissions no GitHub CI (lacraia#115) ==="

audit_workflow_file() {
    local file="$1"
    # permissions no topo do arquivo: linha 'permissions:' sem recuo.
    if grep -qE '^permissions:' "$file"; then
        return 1
    fi
    if grep -qF 'write-all' "$file"; then
        return 1
    fi
    return 0
}

FAILED=0

for wf in "${WORKFLOWS_DIR}"/*.yml "${WORKFLOWS_DIR}"/*.yaml; do
    [ -f "$wf" ] || continue
    if ! audit_workflow_file "$wf"; then
        echo "  [FAIL] Privilégio amplo detectado em $(basename "$wf") (permissions no topo ou write-all)"
        FAILED=1
    else
        echo "  [PASS] $(basename "$wf") com permissions só por job, sem write-all"
    fi
done

if [ -f "$CI_WORKFLOW" ] && grep -qF 'id-token: write' "$CI_WORKFLOW"; then
    echo "  [PASS] ci.yml declara 'id-token: write' (notify OIDC)"
else
    echo "  [FAIL] ci.yml sem 'id-token: write' — notify ci_ready não autentica"
    FAILED=1
fi

if [ $FAILED -ne 0 ]; then
    echo "❌ [RED TEST] Auditoria de permissions falhou."
    exit 1
fi

echo "=== [MUTATION] Testes de Mutação (Sensibilidade a privilégio amplo) ==="
TMP_MUTANT=$(mktemp --suffix=.yml)
trap 'rm -f "$TMP_MUTANT"' EXIT

cat << 'EOF' > "$TMP_MUTANT"
name: Mutante Topo
on: push
permissions:
  contents: write
jobs:
  test:
    runs-on: ubuntu-latest
EOF

if audit_workflow_file "$TMP_MUTANT" >/dev/null 2>&1; then
    echo "  [FAIL] Mutante 1 não foi detectado!"
    exit 1
else
    echo "  [PASS] Mutante 1 (permissions no topo) detectado com sucesso"
fi

cat << 'EOF' > "$TMP_MUTANT"
name: Mutante WriteAll
on: push
jobs:
  test:
    runs-on: ubuntu-latest
    permissions: write-all
EOF

if audit_workflow_file "$TMP_MUTANT" >/dev/null 2>&1; then
    echo "  [FAIL] Mutante 2 não foi detectado!"
    exit 1
else
    echo "  [PASS] Mutante 2 (write-all em job) detectado com sucesso"
fi

echo "✔ [GREEN TEST] Workflows do GitHub e testes de mutação aprovados."

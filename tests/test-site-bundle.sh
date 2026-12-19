#!/usr/bin/env bash
# ==============================================================================
# Suíte de contrato da montagem do site publicado (lacraia#98)
# Especificação permanente: docs/publicacao-site-bundle.md
#
# O pacote do site publicado (site.tar.gz) tem que carregar os arquivos
# GERADOS pela build atual — site/lacraia.apk, site/simbiotyka.apk e
# site/version.json do job deploy-apk — sobre o site estático do
# checkout. Antes desta fiação, o publish subia o site/ do checkout
# sozinho: version.json velho versionado e nenhum APK
# (lacraia.2lp.in/lacraia.apk respondia 404).
#
# Fiação exigida:
#   - deploy-apk sobe o artifact "site-generated" com os três arquivos;
#   - publish baixa "site-bundle" (estático) e DEPOIS "site-generated"
#     sobre o mesmo site/, antes do passo de upload;
#   - o upload do site segue via cccp package upload sob a versão do
#     output do deploy-banca.
# ==============================================================================
set -uo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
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

line_of() {
    # $1 = padrão fixo; imprime o número da primeira linha que casa (ou vazio)
    grep -nF -- "$1" "$WORKFLOW" | head -1 | cut -d: -f1
}

# --- 1. deploy-apk sobe o artifact site-generated com os três arquivos ------------
UPLOAD_LINE="$(line_of 'Upload Generated Site Files')"
if [ -z "$UPLOAD_LINE" ]; then
    not_ok "deploy-apk não tem o passo de upload dos arquivos gerados do site"
else
    BLOCK="$(sed -n "${UPLOAD_LINE},$((UPLOAD_LINE + 10))p" "$WORKFLOW")"
    MISSING=""
    for want in 'name: site-generated' 'site/lacraia.apk' 'site/simbiotyka.apk' 'site/version.json'; do
        printf '%s\n' "$BLOCK" | grep -qF -- "$want" || MISSING="$MISSING $want"
    done
    if [ -z "$MISSING" ]; then
        ok "deploy-apk sobe site-generated com lacraia.apk, simbiotyka.apk e version.json"
    else
        not_ok "upload site-generated incompleto, faltando:$MISSING"
    fi
fi

# --- 2. Ordem no publish: bundle estático -> gerados -> upload -----------------------
DL_BUNDLE="$(line_of 'Download Site Artifact')"
DL_GEN="$(line_of 'Download Generated Site Files')"
UPLOAD_STEP="$(line_of 'Publish Site, APKs & Binaries Atomically')"
if [ -n "$DL_BUNDLE" ] && [ -n "$DL_GEN" ] && [ -n "$UPLOAD_STEP" ] && \
   [ "$DL_BUNDLE" -lt "$DL_GEN" ] && [ "$DL_GEN" -lt "$UPLOAD_STEP" ]; then
    ok "publish baixa site-bundle, depois site-generated, antes do upload"
else
    not_ok "ordem de montagem do site no publish quebrada (bundle=$DL_BUNDLE gerados=$DL_GEN upload=$UPLOAD_STEP)"
fi

# --- 3. O download dos gerados mira o artifact certo, sobre site/ -----------------------
if [ -n "$DL_GEN" ]; then
    BLOCK="$(sed -n "${DL_GEN},$((DL_GEN + 8))p" "$WORKFLOW")"
    if printf '%s\n' "$BLOCK" | grep -qF 'name: site-generated' && printf '%s\n' "$BLOCK" | grep -qF 'path: site'; then
        ok "publish baixa site-generated sobre site/"
    else
        not_ok "download no publish não é do site-generated sobre site/"
    fi
fi

# --- 4. Upload do site segue via cccp package upload sob a versão canônica -------------
if grep -q 'cccp package upload site --version "$VERSION"' "$WORKFLOW"; then
    ok "publish sobe o site via cccp package upload sob \$VERSION"
else
    not_ok "publish não sobe o site via cccp package upload sob \$VERSION"
fi

echo "== test-site-bundle: $PASS ok, $FAIL falhas =="
[ "$FAIL" -eq 0 ]

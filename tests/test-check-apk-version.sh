#!/usr/bin/env bash
# ==============================================================================
# Suíte de contrato do check de versão canônica dos APKs (lacraia#104, gost#87)
# Especificação permanente: docs/versao-canonica-apk.md
#
# Exercita scripts/check-apk-version.sh com um dublê determinístico de
# `aapt` (sem toolchain Android) e fixtures de badging:
#   - derivação do versionCode: contador dev de -dev.<N>; fórmula semver
#     X*10000+Y*100+Z em versão estável;
#   - fail-fast ERR_VERSION_FILE_MISSING sem arquivo VERSION;
#   - APKs conformes dos dois pacotes passam; versionName com sufixo
#     -dev duplicado (o caso publicado em in.twolp.lacraia), versionName
#     e versionCode velhos (o caso 252 publicado), versionCode e pacote
#     divergentes falham com ERR_VERSION_DIVERGENCE;
#   - fiação: módulos Gradle sem override por propriedade/ambiente e CI
#     invocando o check sobre os dois APKs no job deploy-apk.
# ==============================================================================
set -uo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
CHECK="$REPO_ROOT/scripts/check-apk-version.sh"
ANDROID_DIR="$REPO_ROOT/packages/lacraia-android"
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

TMP_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_DIR"' EXIT

# --- Dublê determinístico de aapt -------------------------------------------
mkdir -p "$TMP_DIR/bin"
cat > "$TMP_DIR/bin/aapt" <<'EOF'
#!/usr/bin/env bash
if [ "${1:-}" = "dump" ] && [ "${2:-}" = "badging" ]; then
    cat "${FAKE_BADGING:?FAKE_BADGING nao definido}"
    exit 0
fi
echo "aapt duble: uso nao suportado: $*" >&2
exit 1
EOF
chmod +x "$TMP_DIR/bin/aapt"
export PATH="$TMP_DIR/bin:$PATH"

write_badging() {
    # $1 = arquivo de saída, $2 = versionCode, $3 = versionName, $4 = pacote
    # Linha idêntica à do aapt real (build-tools atuais), incluindo os
    # campos-armadilha platformBuildVersionName e compileSdkVersionCodename
    # — um fixture simplificado deixou passar um erro de extração do nome
    # do pacote que a CI real pegou no PR #105 (run 3789).
    cat > "$1" <<EOF
package: name='$4' versionCode='$2' versionName='$3' platformBuildVersionCode='34' platformBuildVersionName='14' compileSdkVersion='34' compileSdkVersionCodename='14'
sdkVersion:'26'
targetSdkVersion:'34'
EOF
}

CANONICAL='0.2.0-dev.362+20261214.983d409'
VERSION_DEV="$TMP_DIR/VERSION-dev"
printf '%s\n' "$CANONICAL" > "$VERSION_DEV"
VERSION_STABLE="$TMP_DIR/VERSION-stable"
printf '1.2.3\n' > "$VERSION_STABLE"
FAKE_APK="$TMP_DIR/lacraia.apk"
printf 'apk-falso-para-o-duble-de-aapt' > "$FAKE_APK"

# --- 1. Derivação: contador dev vira versionCode ----------------------------
OUT="$("$CHECK" --version-file "$VERSION_DEV" --version-code 2>"$TMP_DIR/err")"
if [ "$OUT" = "362" ]; then
    ok "versionCode derivado do contador dev (362)"
else
    not_ok "versionCode derivado do contador dev (esperado 362, obtido '$OUT': $(cat "$TMP_DIR/err"))"
fi

# --- 2. Derivação: versão estável usa a fórmula semver ------------------------
# Fixture 1.2.3 (major >= 1): com 0.2.0 um mutante 10000->1000 na fórmula
# sobreviveria, porque 0*10000 == 0*1000 (mutação dirigida, fase 7).
OUT="$("$CHECK" --version-file "$VERSION_STABLE" --version-code 2>"$TMP_DIR/err")"
if [ "$OUT" = "10203" ]; then
    ok "versionCode de versão estável pela fórmula semver (10203)"
else
    not_ok "versionCode de versão estável (esperado 10203, obtido '$OUT': $(cat "$TMP_DIR/err"))"
fi

# --- 3. Fail-fast: VERSION ausente --------------------------------------------
OUT="$("$CHECK" --version-file "$TMP_DIR/VERSION-inexistente" --version-code 2>"$TMP_DIR/err")"
if [ -z "$OUT" ] && grep -q 'ERR_VERSION_FILE_MISSING' "$TMP_DIR/err"; then
    ok "VERSION ausente aborta com ERR_VERSION_FILE_MISSING"
else
    not_ok "VERSION ausente deveria abortar com ERR_VERSION_FILE_MISSING (saída '$OUT', erro: $(cat "$TMP_DIR/err"))"
fi

# --- 4. Checks conformes dos dois pacotes --------------------------------------
export FAKE_BADGING="$TMP_DIR/badging-app"
write_badging "$FAKE_BADGING" 362 "$CANONICAL" 'in.twolp.lacraia.app'
if "$CHECK" --version-file "$VERSION_DEV" "$FAKE_APK" 'in.twolp.lacraia.app' >"$TMP_DIR/out" 2>"$TMP_DIR/err"; then
    ok "APK do in.twolp.lacraia.app conforme passa no check"
else
    not_ok "APK do in.twolp.lacraia.app conforme deveria passar ($(cat "$TMP_DIR/err"))"
fi

export FAKE_BADGING="$TMP_DIR/badging-sim"
write_badging "$FAKE_BADGING" 362 "$CANONICAL" 'in.twolp.lacraia.simbiotyka'
if "$CHECK" --version-file "$VERSION_DEV" "$FAKE_APK" 'in.twolp.lacraia.simbiotyka' >"$TMP_DIR/out" 2>"$TMP_DIR/err"; then
    ok "APK do in.twolp.lacraia.simbiotyka conforme passa no check"
else
    not_ok "APK do in.twolp.lacraia.simbiotyka conforme deveria passar ($(cat "$TMP_DIR/err"))"
fi

# --- 5. Vermelho: sufixo -dev duplicado (o caso publicado em in.twolp.lacraia) --
export FAKE_BADGING="$TMP_DIR/badging-dup"
write_badging "$FAKE_BADGING" 362 '0.2.0-dev.362+20261214.983d409-dev.20261214.8d1c134' 'in.twolp.lacraia.app'
if "$CHECK" --version-file "$VERSION_DEV" "$FAKE_APK" 'in.twolp.lacraia.app' >"$TMP_DIR/out" 2>"$TMP_DIR/err"; then
    not_ok "versionName com sufixo duplicado deveria falhar"
elif grep -q 'ERR_VERSION_DIVERGENCE' "$TMP_DIR/err"; then
    ok "versionName com sufixo duplicado falha com ERR_VERSION_DIVERGENCE"
else
    not_ok "versionName com sufixo duplicado sem ERR_VERSION_DIVERGENCE ($(cat "$TMP_DIR/err"))"
fi

# --- 6. Vermelho: carimbo velho 252 (o caso publicado nos dois apps) -----------
export FAKE_BADGING="$TMP_DIR/badging-252"
write_badging "$FAKE_BADGING" 252 '0.2.0-dev.252+20261102' 'in.twolp.lacraia.simbiotyka'
if "$CHECK" --version-file "$VERSION_DEV" "$FAKE_APK" 'in.twolp.lacraia.simbiotyka' >"$TMP_DIR/out" 2>"$TMP_DIR/err"; then
    not_ok "carimbo velho 252 deveria falhar"
elif grep -q 'ERR_VERSION_DIVERGENCE' "$TMP_DIR/err"; then
    ok "carimbo velho 252 falha com ERR_VERSION_DIVERGENCE"
else
    not_ok "carimbo velho 252 sem ERR_VERSION_DIVERGENCE ($(cat "$TMP_DIR/err"))"
fi

# --- 7. Vermelho: versionCode divergente ---------------------------------------
export FAKE_BADGING="$TMP_DIR/badging-code"
write_badging "$FAKE_BADGING" 999 "$CANONICAL" 'in.twolp.lacraia.app'
if "$CHECK" --version-file "$VERSION_DEV" "$FAKE_APK" 'in.twolp.lacraia.app' >"$TMP_DIR/out" 2>"$TMP_DIR/err"; then
    not_ok "versionCode divergente deveria falhar"
elif grep -q 'ERR_VERSION_DIVERGENCE' "$TMP_DIR/err"; then
    ok "versionCode divergente falha com ERR_VERSION_DIVERGENCE"
else
    not_ok "versionCode divergente sem ERR_VERSION_DIVERGENCE ($(cat "$TMP_DIR/err"))"
fi

# --- 8. Vermelho: pacote divergente ---------------------------------------------
export FAKE_BADGING="$TMP_DIR/badging-pkg"
write_badging "$FAKE_BADGING" 362 "$CANONICAL" 'in.twolp.lacraia.simbiotyka'
if "$CHECK" --version-file "$VERSION_DEV" "$FAKE_APK" 'in.twolp.lacraia.app' >"$TMP_DIR/out" 2>"$TMP_DIR/err"; then
    not_ok "pacote divergente deveria falhar"
elif grep -q 'ERR_VERSION_DIVERGENCE' "$TMP_DIR/err"; then
    ok "pacote divergente falha com ERR_VERSION_DIVERGENCE"
else
    not_ok "pacote divergente sem ERR_VERSION_DIVERGENCE ($(cat "$TMP_DIR/err"))"
fi

# --- 9. Sem aapt: ERR_AAPT_AUSENTE (nada de instalar em runtime) ----------------
export FAKE_BADGING="$TMP_DIR/badging-app"
write_badging "$FAKE_BADGING" 362 "$CANONICAL" 'in.twolp.lacraia.app'
mkdir -p "$TMP_DIR/sem-aapt"
for tool in bash cat grep sed tr ls sort tail dirname; do
    ln -s "$(command -v "$tool")" "$TMP_DIR/sem-aapt/$tool"
done
OUT="$(env -i PATH="$TMP_DIR/sem-aapt" HOME="$TMP_DIR" "$CHECK" --version-file "$VERSION_DEV" "$FAKE_APK" 'in.twolp.lacraia.app' 2>&1)"
if printf '%s' "$OUT" | grep -q 'ERR_AAPT_AUSENTE'; then
    ok "sem aapt o check aborta com ERR_AAPT_AUSENTE"
else
    not_ok "sem aapt o check deveria abortar com ERR_AAPT_AUSENTE (obtido: $OUT)"
fi

# --- 10. Fiação dos módulos Gradle: VERSION é a fonte única ---------------------
GRADLE_FAIL=0
for mod in app simbiotyka; do
    gradle_file="$ANDROID_DIR/$mod/build.gradle.kts"
    if ! grep -q 'VERSION' "$gradle_file"; then
        GRADLE_FAIL=1
        echo "  $mod: build.gradle.kts não lê o VERSION" >&2
    fi
    if grep -qE 'findProperty\("version(Name|Code)"\)|getenv\("VERSION_(NAME|CODE)"\)' "$gradle_file"; then
        GRADLE_FAIL=1
        echo "  $mod: override de versão por propriedade/ambiente ainda presente" >&2
    fi
done
if [ "$GRADLE_FAIL" -eq 0 ]; then
    ok "módulos Gradle leem o VERSION sem override por propriedade/ambiente"
else
    not_ok "módulos Gradle ainda permitem override de versão"
fi

# --- 11. Fiação da CI: check invocado sobre os dois APKs -------------------------
if grep -q 'check-apk-version.sh dist/lacraia.apk in.twolp.lacraia.app' "$WORKFLOW" && \
   grep -q 'check-apk-version.sh dist/simbiotyka.apk in.twolp.lacraia.simbiotyka' "$WORKFLOW"; then
    ok "CI invoca o check sobre os dois APKs no deploy-apk"
else
    not_ok "CI não invoca o check sobre os dois APKs no deploy-apk"
fi

echo "== test-check-apk-version: $PASS ok, $FAIL falhas =="
[ "$FAIL" -eq 0 ]

#!/usr/bin/env bash
# Cross-compila a crate lacraia-jni (core embarcado) para Android e copia
# a .so para o jniLibs do app :app (ticket #91).
#
# Uso:
#   ANDROID_NDK_HOME=/caminho/do/ndk bash scripts/build-native-android.sh [abi ...]
#
# Sem argumentos, compila só arm64-v8a (prioridade). ABIs suportadas:
# arm64-v8a, armeabi-v7a, x86_64.
# Requer: rustup com os targets android instalados e um NDK (r26+).
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
JNILIBS="${ROOT_DIR}/packages/lacraia-android/app/src/main/jniLibs"

NDK="${ANDROID_NDK_HOME:-${ANDROID_NDK_ROOT:-}}"
if [ -z "${NDK}" ] || [ ! -d "${NDK}" ]; then
    echo "ERRO: ANDROID_NDK_HOME (ou ANDROID_NDK_ROOT) precisa apontar para um NDK instalado." >&2
    exit 1
fi

# Toolchain do NDK (host linux-x86_64 ou darwin-x86_64/arm64)
TOOLCHAIN="$(ls -d "${NDK}"/toolchains/llvm/prebuilt/*/ 2>/dev/null | head -n1 || true)"
if [ -z "${TOOLCHAIN}" ]; then
    echo "ERRO: toolchain LLVM não encontrada em ${NDK}/toolchains/llvm/prebuilt/" >&2
    exit 1
fi
API="${ANDROID_API:-26}"

declare -A TARGETS=(
    ["arm64-v8a"]="aarch64-linux-android"
    ["armeabi-v7a"]="armv7-linux-androideabi"
    ["x86_64"]="x86_64-linux-android"
)

ABIS=("$@")
if [ "${#ABIS[@]}" -eq 0 ]; then
    ABIS=("arm64-v8a")
fi

for abi in "${ABIS[@]}"; do
    target="${TARGETS[${abi}]:-}"
    if [ -z "${target}" ]; then
        echo "ERRO: ABI desconhecida: ${abi} (use arm64-v8a, armeabi-v7a ou x86_64)" >&2
        exit 1
    fi
    clang="${TOOLCHAIN}bin/${target}${API}-clang"
    clangxx="${TOOLCHAIN}bin/${target}${API}-clang++"
    if [ "${abi}" = "armeabi-v7a" ]; then
        clang="${TOOLCHAIN}bin/armv7a-linux-androideabi${API}-clang"
        clangxx="${TOOLCHAIN}bin/armv7a-linux-androideabi${API}-clang++"
    fi
    ar="${TOOLCHAIN}bin/llvm-ar"

    echo "★ Compilando lacraia-jni para ${abi} (${target}, API ${API})..."
    rustup target add "${target}" >/dev/null 2>&1 || true
    snake="${target//-/_}"
    upper_snake="$(echo "${snake}" | tr '[:lower:]' '[:upper:]')"

    # bindgen do rquickjs-sys (feature ligada na lacraia-jni para Android):
    # precisa de libclang do host e do sysroot do NDK.
    libclang_path="${LIBCLANG_PATH:-}"
    if [ -z "${libclang_path}" ]; then
        for d in /usr/lib/llvm-*/lib /usr/lib/x86_64-linux-gnu "${TOOLCHAIN}lib"; do
            if ls "${d}"/libclang*.so* >/dev/null 2>&1; then libclang_path="${d}"; break; fi
        done
    fi
    sysroot="${TOOLCHAIN}sysroot"
    bindgen_target="${target}"
    if [ "${abi}" = "armeabi-v7a" ]; then
        bindgen_target="armv7a-linux-androideabi"
    fi

    env \
        "CC_${snake}=${clang}" \
        "CXX_${snake}=${clangxx}" \
        "AR_${snake}=${ar}" \
        "CARGO_TARGET_${upper_snake}_LINKER=${clang}" \
        "LIBCLANG_PATH=${libclang_path}" \
        "BINDGEN_EXTRA_CLANG_ARGS=--sysroot=${sysroot} --target=${bindgen_target}${API}" \
        cargo build --release -p lacraia-jni --target "${target}" \
        --manifest-path "${ROOT_DIR}/Cargo.toml"

    mkdir -p "${JNILIBS}/${abi}"
    cp "${ROOT_DIR}/target/${target}/release/liblacraia_jni.so" "${JNILIBS}/${abi}/"
    echo "  → ${JNILIBS}/${abi}/liblacraia_jni.so ($(du -h "${JNILIBS}/${abi}/liblacraia_jni.so" | cut -f1))"
done

echo "✔ Bibliotecas nativas prontas em ${JNILIBS}"

# jniLibs — core nativo embarcado

`liblacraia_jni.so` (crate `lacraia-jni`, ticket #91) é gerada por
`scripts/build-native-android.sh` e copiada para `<abi>/` em tempo de
build/CI. O binário **não é versionado** (ver `.gitignore`); este
diretório existe para documentar o layout esperado pelo Gradle:

    jniLibs/arm64-v8a/liblacraia_jni.so

use std::fs;
use std::path::PathBuf;

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
}

fn github_workflow() -> String {
    let root = repo_root();
    let github_yml = root.join(".github/workflows/ci.yml");
    assert!(
        github_yml.is_file(),
        ".github/workflows/ci.yml deve existir (workflow único da La Craia desde o lacraia#115)"
    );
    fs::read_to_string(&github_yml).expect("ler .github/workflows/ci.yml")
}

#[test]
fn test_github_workflow_is_the_single_canonical_workflow() {
    let root = repo_root();

    // O workflow da forja acabou (#107 absorvido pelo #115): nenhum
    // job roda no runner local, nem como publicador.
    assert!(
        !root.join(".forgejo/workflows/ci.yml").exists(),
        ".forgejo/workflows/ci.yml não deve existir: a esteira é única, no GitHub (lacraia#115)"
    );

    let content = github_workflow();

    assert!(
        content.contains("runs-on: ubuntu-latest"),
        "workflow deve usar 'runs-on: ubuntu-latest'"
    );
    assert!(
        content.contains("github.server_url == 'https://github.com'"),
        "jobs devem ter guarda de server_url pra serem no-op se outra forja ler o arquivo"
    );
    assert!(
        content.contains("safe.directory"),
        "job em contêiner deve registrar o workspace como safe.directory"
    );
    assert!(
        content.contains("CARGO_HOME"),
        "passo do registro deve gravar a config também em $CARGO_HOME (quati#26)"
    );

    // O job de checks carrega as suítes de contrato da publicação.
    for cmd in [
        "cargo fmt --check",
        "cargo clippy --workspace -- -D warnings",
        "cargo test --workspace",
        "bash tests/audit_cd_workflow.sh",
        "bash tests/test-check-apk-version.sh",
        "bash tests/test-resolve-publish-version.sh",
        "bash tests/test-site-bundle.sh",
        "cccp check --strict",
    ] {
        assert!(
            content.contains(cmd),
            "workflow deve conter o comando de checks '{cmd}'"
        );
    }

    // Todos os jobs da esteira vivem neste arquivo.
    for job in [
        "deploy-banca",
        "deploy-apk",
        "publish",
        "version-bump",
        "notify",
        "build-container",
    ] {
        assert!(
            content.contains(job),
            "workflow único deve conter o job '{job}'"
        );
    }

    // Hermeticidade e desacoplamento: nada de instalação em runtime,
    // nada de imagem pelo registro interno, nada de CD direto, nada
    // do par no_proxy/NO_PROXY (o compilador do GitHub rejeita o
    // arquivo inteiro com ele).
    for forbidden in [
        "NO_PROXY",
        "gambi.2lp.in/lumen/gost-ci",
        "watchtower",
        "wrangler",
        "apt-get",
        "pip install",
        "cargo install",
        ".forgejo/workflows",
    ] {
        assert!(
            !content.contains(forbidden),
            "workflow não deve conter '{forbidden}'"
        );
    }
}

#[test]
fn test_github_workflow_carries_delivery_and_notify() {
    let content = github_workflow();

    // deploy-apk: core nativo embarcado, prova da .so e versão
    // canônica dos dois APKs. Sem a chave da fábrica no GitHub, o
    // job garante a keystore de debug descartável que o fallback
    // do signingConfig espera (senão o packageRelease morre sem
    // storeFile — run 51324190600).
    for needle in [
        "scripts/build-native-android.sh",
        "keytool",
        "debug.keystore",
        "gradlew assembleRelease",
        "lib/arm64-v8a/liblacraia_jni.so",
        "check-apk-version.sh dist/lacraia.apk in.twolp.lacraia.app",
        "check-apk-version.sh dist/simbiotyka.apk in.twolp.lacraia.simbiotyka",
    ] {
        assert!(
            content.contains(needle),
            "deploy-apk deve conter '{needle}'"
        );
    }

    // publish: fonte única da versão de publicação e upload pros
    // Generic Packages da Gambi sob a versão do deploy-banca.
    for needle in [
        "scripts/resolve-publish-version.sh",
        "cccp package upload",
        "VERSION: ${{ needs.deploy-banca.outputs.version }}",
        "vars.FORGE_URL",
        "vars.FORGE_REPO",
    ] {
        assert!(content.contains(needle), "publish deve conter '{needle}'");
    }

    // version-bump: a versão avança pelo cccp, nunca à mão.
    assert!(
        content.contains("cccp gen-version"),
        "version-bump deve calcular a versão via 'cccp gen-version'"
    );

    // notify: fase final canônica ci_ready, OIDC sem segredo, com o
    // manifesto publicado na URL padronizada de recuperação.
    for needle in [
        "id-token: write",
        "X-GitHub-Event: ci_ready",
        "ci-manifest.json",
        "releases/latest/download/ci-manifest.json",
        "vars.GOSSNAB_URL",
        "vars.GOSSNAB_AUDIENCE",
        "/api/v1/webhooks/github",
    ] {
        assert!(content.contains(needle), "notify deve conter '{needle}'");
    }

    // Segredos separados por função (decisão da Lumen, 2026-12-23,
    // lacraia#115): publish usa o token de pacotes, version-bump o de
    // repositório; nada de segredo único combinado. O notify é OIDC
    // e não usa segredo nenhum.
    let total_secrets = content.matches("secrets.").count();
    let packages_token = content.matches("secrets.GAMBI_PACKAGES_TOKEN").count();
    let repo_token = content.matches("secrets.GAMBI_REPO_TOKEN").count();
    assert_eq!(
        packages_token, 1,
        "publish deve usar secrets.GAMBI_PACKAGES_TOKEN (uma única vez)"
    );
    assert_eq!(
        repo_token, 1,
        "version-bump deve usar secrets.GAMBI_REPO_TOKEN (uma única vez)"
    );
    assert!(
        !content.contains("secrets.GAMBI_2LP_IN_TOKEN"),
        "o segredo único GAMBI_2LP_IN_TOKEN não pode voltar ao workflow"
    );
    assert_eq!(
        total_secrets,
        packages_token + repo_token,
        "todo 'secrets.' do workflow deve ser um dos dois segredos por função (notify é OIDC, sem segredo)"
    );
}

#[test]
fn test_canonical_images_come_from_ghcr() {
    let content = github_workflow();

    assert!(
        content.contains("image: ghcr.io/lumenpink/gost-ci-cross:latest"),
        "jobs com gost-ci-cross devem usar a imagem pelo GHCR"
    );
    assert!(
        content.contains("image: ghcr.io/lumenpink/gost-ci-android:latest"),
        "job deploy-apk deve usar a imagem gost-ci-android pelo GHCR"
    );
    assert!(
        !content.contains("gambi.2lp.in/lumen/gost-ci"),
        "workflow não deve referenciar imagens gost-ci pelo registro interno"
    );
}

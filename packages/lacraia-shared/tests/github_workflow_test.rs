use std::fs;
use std::path::PathBuf;

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
}

#[test]
fn test_github_workflow_mirrors_canonical_checks_only() {
    let root = repo_root();
    let github_yml = root.join(".github/workflows/ci.yml");

    assert!(
        github_yml.is_file(),
        ".github/workflows/ci.yml deve existir (espelho de checks pro GitHub Actions)"
    );

    let content = fs::read_to_string(&github_yml).expect("ler .github/workflows/ci.yml");

    assert!(
        content.contains("runs-on: ubuntu-latest"),
        "workflow do GitHub deve usar 'runs-on: ubuntu-latest'"
    );
    assert!(
        content.contains("github.server_url == 'https://github.com'"),
        "job deve ter guarda de server_url pra ser no-op se a Forgejo ler o arquivo"
    );
    assert!(
        content.contains("image: ghcr.io/lumenpink/gost-ci-cross:latest"),
        "job de checks do GitHub deve usar a imagem hermetica pelo GHCR, mesma tag do canonico"
    );
    assert!(
        content.contains("safe.directory"),
        "job em conteiner deve registrar o workspace como safe.directory"
    );
    assert!(
        content.contains("CARGO_HOME"),
        "passo do registro deve gravar a config tambem em $CARGO_HOME (quati#26)"
    );

    // Equivalencia com o job de checks do workflow canonico da Gambi.
    let canonical = fs::read_to_string(root.join(".forgejo/workflows/ci.yml"))
        .expect("ler .forgejo/workflows/ci.yml");
    for cmd in [
        "cargo fmt --check",
        "cargo clippy --workspace -- -D warnings",
        "cargo test --workspace",
        "bash tests/audit_cd_workflow.sh",
        "cccp check --strict",
    ] {
        assert!(
            canonical.contains(cmd),
            "workflow canonico deve conter '{cmd}'"
        );
        assert!(
            content.contains(cmd),
            "workflow do GitHub deve espelhar o comando '{cmd}' do canonico"
        );
    }

    // Sem segredos, sem publish/CD, sem host interno de imagem: publicar
    // e so na Gambi. O par no_proxy/NO_PROXY no mesmo env tambem e
    // proibido aqui: o compilador de workflows do GitHub rejeita o
    // arquivo inteiro com ele.
    for forbidden in [
        "secrets.",
        "deploy-banca",
        "deploy-apk",
        "publish",
        "cccp package upload",
        "cargo zigbuild",
        "assembleRelease",
        "gambi.2lp.in/lumen/gost-ci",
        "NO_PROXY",
    ] {
        assert!(
            !content.contains(forbidden),
            "workflow do GitHub nao deve conter '{forbidden}'"
        );
    }
}

#[test]
fn test_canonical_images_come_from_ghcr() {
    let root = repo_root();
    let canonical = fs::read_to_string(root.join(".forgejo/workflows/ci.yml"))
        .expect("ler .forgejo/workflows/ci.yml");

    assert!(
        canonical.contains("image: ghcr.io/lumenpink/gost-ci-cross:latest"),
        "jobs com gost-ci-cross do canonico devem usar a imagem pelo GHCR, mesma tag"
    );
    assert!(
        canonical.contains("image: ghcr.io/lumenpink/gost-ci-android:latest"),
        "job deploy-apk do canonico deve usar a imagem gost-ci-android pelo GHCR, mesma tag"
    );
    assert!(
        !canonical.contains("gambi.2lp.in/lumen/gost-ci"),
        "canonico nao deve mais referenciar imagens gost-ci pelo registro interno"
    );
    // O publish/CD continua existindo e exclusivo do canonico.
    for job in ["deploy-banca", "deploy-apk", "publish"] {
        assert!(
            canonical.contains(job),
            "workflow canonico deve manter o job '{job}'"
        );
    }
    assert!(
        canonical.contains("cccp package upload"),
        "workflow canonico deve manter o upload de pacotes do publish"
    );
}

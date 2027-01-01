use serde_json::{Value, json};
use smithplates_jpa_java::generate;
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

fn model() -> Value {
    serde_json::from_str(include_str!("sql-entities/model.json")).unwrap()
}

fn settings() -> Value {
    serde_json::from_str(include_str!("sql-entities/settings.json")).unwrap()
}

fn with_services() -> Value {
    let mut model = model();
    let shapes = &mut model["shapes"];
    shapes["example#Read"] = json!({"type":"operation","output":{"target":"example#Result"}});
    shapes["example#Result"] = json!({"type":"structure"});
    for id in ["example#Second", "example#First"] {
        shapes[id] = json!({
            "type":"service","version":"1","traits":{"smithplates.codegen.sql#sqlService":{}},
            "operations":[{"target":"example#Read"}]
        });
    }
    model
}

fn cli(root: &Path, model: &Value, settings: &Value, args: &[&str]) -> Output {
    fs::write(root.join("settings.json"), settings.to_string()).unwrap();
    fs::write(root.join("model.json"), model.to_string()).unwrap();
    Command::new(env!("CARGO_BIN_EXE_smithplates-jpa-java"))
        .current_dir(root)
        .env_remove("SMITHY_ROOT_DIR")
        .env_remove("SMITHY_PLUGIN_DIR")
        .args(["--settings", "settings.json"])
        .args(args)
        .stdin(fs::File::open(root.join("model.json")).unwrap())
        .output()
        .unwrap()
}

fn files(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut tree = BTreeMap::new();
    for entry in fs::read_dir(dir).unwrap() {
        let entry = entry.unwrap();
        let name = PathBuf::from(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            for (path, bytes) in files(&entry.path()) {
                tree.insert(name.join(path), bytes);
            }
        } else {
            tree.insert(name, fs::read(entry.path()).unwrap());
        }
    }
    tree
}

#[test]
fn cli_and_library_reproduce_all_entities_and_postgres_ddl() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let expected = files(Path::new("tests/sql-entities/expected"));
    let result = generate(&model(), &settings(), root).unwrap();
    assert!(result.warnings.is_empty());
    assert_eq!(result.artifacts, expected);
    assert!(fs::read_dir(root).unwrap().next().is_none());

    let out = cli(root, &model(), &settings(), &["--output", "out"]);
    assert!(out.status.success(), "{out:?}");
    assert!(out.stdout.is_empty() && out.stderr.is_empty());
    assert_eq!(files(&root.join("out")), expected);
}

#[test]
fn cli_reports_java_provider_name() {
    let out = Command::new(env!("CARGO_BIN_EXE_smithplates-jpa-java"))
        .arg("--version")
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        String::from_utf8(out.stdout).unwrap().trim(),
        format!("smithplates-jpa-java {}", env!("CARGO_PKG_VERSION"))
    );
}

#[test]
fn standalone_rejects_reserved_keys_in_validation_order() {
    let dir = tempfile::tempdir().unwrap();
    let outputs = json!([{"sourceOutputDir":"src","testOutputDir":"tests"}]);
    let config = json!({"java":{"openTelemetry":{}, "sql":{
        "migrationDiff":{}, "openTelemetry":{}, "sqlite":{"enable":true},
        "migrationEngine":{}, "outputs":outputs
    }}});
    let expected = concat!(
        "smithplates.java.openTelemetry is supported only for python\n",
        "smithplates.java.sql.migrationEngine is supported only for python\n",
        "smithplates.java.sql.openTelemetry is supported only for python\n",
        "smithplates.java.sql.sqlite requires `migrationLocation` when `enable` is true\n",
        "smithplates.java.sql.migrationDiff is supported only for python"
    );
    let error = generate(&model(), &config, dir.path()).unwrap_err();
    assert_eq!(error.stage, "settings");
    assert_eq!(error.message, expected);
    let out = cli(dir.path(), &model(), &config, &["--output", "out"]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains(expected));
    assert!(!dir.path().join("out").exists());

    let invalid = json!({"java":{"sql":{
        "MigrationEngine":{}, "migrationDiff":null, "outputs":outputs
    }}});
    assert_eq!(
        generate(&model(), &invalid, dir.path())
            .unwrap_err()
            .message,
        concat!(
            "smithplates.java.sql.MigrationEngine: use `migrationEngine` with a non-null object\n",
            "smithplates.java.sql.migrationDiff: use `migrationDiff` with a non-null object"
        )
    );
    let other = json!({"python":{
        "enableExternalTemplates":true, "templateSourcesDirectory":"pages",
        "openTelemetry":{"enabled":true}, "sql":{"outputs":outputs}
    }});
    assert_eq!(
        generate(&model(), &other, dir.path()).unwrap_err().message,
        "expected only java.sql settings"
    );
    for id in ["rust", "TypeScript", "Python"] {
        let shared = json!({(id):{"sql":{"outputs":outputs}}});
        assert_eq!(
            generate(&model(), &shared, dir.path()).unwrap_err().message,
            format!(
                "smithplates.{id}.sql: missing codegen output deck: classpath:{id}/src/db/outputs.json; specify `templateDirectory`"
            )
        );
    }
}

#[test]
fn standalone_validates_other_sql_blocks_before_rejecting_their_language() {
    let dir = tempfile::tempdir().unwrap();
    let mut shared = settings();
    shared["python"] = json!({
        "openTelemetry":{"enabled":"bad"},
        "sql":{
            "outputs":[{"sourceOutputDir":"src","testOutputDir":"tests"}],
            "migrationEngine":{"enabled":"yes"}, "migrationDiff":{}
        }
    });
    let expected = concat!(
        "smithplates.python.openTelemetry.enabled must be a boolean\n",
        "smithplates.python.sql.migrationEngine.enabled must be a boolean\n",
        "smithplates.python.sql.migrationDiff: missing field `baseline`"
    );
    let error = generate(&model(), &shared, dir.path()).unwrap_err();
    assert_eq!(error.stage, "settings");
    assert_eq!(error.message, expected);
    let out = cli(dir.path(), &model(), &shared, &["--output", "out"]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains(expected));
    assert!(!dir.path().join("out").exists());
}

#[test]
fn java_settings_default_root_namespace_only_for_classpath_sql_decks() {
    use smithplates_jpa_java::Generator;
    use smithplates_sql_core::settings;

    let outputs = json!([{"sourceOutputDir":"src","testOutputDir":"tests"}]);
    let generic = json!({"java":{"sql":{"outputs":outputs}}});
    let error = settings::normalize(&generic).unwrap_err();
    assert!(
        error.contains("requires provider settings policy"),
        "{error}"
    );
    assert!(!error.contains("supported bundled languages"), "{error}");
    let normalized = settings::normalize_for::<Generator>(&generic).unwrap();
    assert_eq!(normalized["java"]["sql"]["rootNamespace"], "generated");

    let normalized = settings::normalize_for::<Generator>(&json!({"java":{"sql":{
        "templateDirectory":"classpath:java/src/db/","outputs":outputs
    }}}))
    .unwrap();
    assert_eq!(normalized["java"]["sql"]["rootNamespace"], "generated");

    let mut replacement = json!({"java":{"enableExternalTemplates":true,"sql":{
        "templateDirectory":".","outputs":outputs
    }}});
    let generic = settings::normalize(&replacement).unwrap();
    assert!(generic["java"]["sql"].get("rootNamespace").is_none());
    let normalized = settings::normalize_for::<Generator>(&replacement).unwrap();
    assert_eq!(generic, normalized);
    assert!(normalized["java"]["sql"].get("rootNamespace").is_none());
    replacement["java"]["sql"]["rootNamespace"] = "custom".into();
    let normalized = settings::normalize_for::<Generator>(&replacement).unwrap();
    assert_eq!(normalized["java"]["sql"]["rootNamespace"], "custom");
}

#[test]
fn dialect_free_entries_emit_each_projected_table_once_for_any_matching_service() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let config = json!({"java":{"sql":{"outputs":[
        {"sourceOutputDir":"src","testOutputDir":"test"},
        {"sourceOutputDir":"skip","testOutputDir":"test","services":["Unknown"]},
        {"sourceOutputDir":"src","testOutputDir":"test","packageName":"app","services":["example#First"]}
    ]}}});
    for (projection, selected) in [(model(), false), (with_services(), true)] {
        let result = generate(&projection, &config, root).unwrap();
        let mut expected = Vec::new();
        for (ns, class) in [
            ("accounts", "Account"),
            ("profiles", "Profile"),
            ("profiles", "Membership"),
        ] {
            expected.push(PathBuf::from(format!(
                "src/generated/example/{ns}/{class}.java"
            )));
            if selected {
                expected.push(PathBuf::from(format!("src/app/{class}.java")));
            }
        }
        expected.sort();
        assert_eq!(
            result.artifacts.keys().cloned().collect::<Vec<_>>(),
            expected
        );
        let name = if selected {
            "with-services"
        } else {
            "tables-only"
        };
        let out = cli(root, &projection, &config, &["--output", name]);
        assert!(out.status.success(), "{out:?}");
        assert_eq!(files(&root.join(name)), result.artifacts);
        let warnings = result
            .warnings
            .iter()
            .map(|w| format!("smithplates: warning: {w}\n"))
            .collect::<String>();
        assert_eq!(String::from_utf8(out.stderr).unwrap(), warnings);
        if selected {
            assert_eq!(
                result.warnings,
                [
                    "java.sql.outputs[1]: no @sqlService matches filter; available services: example#First, example#Second"
                ]
            );
        } else {
            assert_eq!(result.warnings.len(), 2);
        }
    }
}

#[test]
fn additional_templates_use_service_context_and_share_entity_paths() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let mut config = settings();
    config["java"]["enableExternalTemplates"] = true.into();
    config["java"]["sql"]["additionalTemplatesDirectory"] = ".".into();
    let mut deck = json!({"shared":[
        {"id":"manifest","artifactKind":"src","template":"manifest.txt",
         "binding":{"type":"service"},"outputPath":"{{serviceName}}.txt"},
        {"id":"raw","type":"static","artifactKind":"test","filePath":"data.bin","copyToPath":"data.bin"}
    ]});
    fs::write(root.join("outputs.json"), deck.to_string()).unwrap();
    fs::write(root.join("data.bin"), [0, 255, 1]).unwrap();
    let source = root.join("manifest.txt");
    fs::write(
        &source,
        "{{ language }}:{{ role }} {{ service.id }} {{ package }}",
    )
    .unwrap();
    let no_services = generate(&model(), &config, root).unwrap();
    assert_eq!(
        no_services.artifacts,
        files(Path::new("tests/sql-entities/expected"))
    );

    let projection = with_services();
    let result = generate(&projection, &config, root).unwrap();
    assert_eq!(result.artifacts.len(), 7);
    assert_eq!(
        result.artifacts[Path::new("src/First.txt")],
        b"java:sql example#First generated.example"
    );
    assert_eq!(result.artifacts[Path::new("test/data.bin")], [0, 255, 1]);

    fs::write(&source, "{% if false %}{{ service.missing }}{% endif %}").unwrap();
    let out = cli(root, &projection, &config, &["--inspect", "src/First.txt"]);
    assert!(out.status.success(), "{out:?}");
    let contexts: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(contexts[0]["values"]["service"]["id"], "example#First");
    assert_eq!(contexts[0]["types"]["service"], "Service");
    assert!(contexts[0]["types"].get("sql_protocol").is_none());
    for path in [
        "src/generated/example/accounts/Account.java",
        "test/data.bin",
    ] {
        let out = cli(root, &projection, &config, &["--inspect", path]);
        assert!(!out.status.success());
        assert!(String::from_utf8_lossy(&out.stderr).contains("no template planned"));
    }
    let out = cli(root, &projection, &config, &["--output", "out"]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("no field `missing` on Service"));
    assert!(!root.join("out").exists());

    // Reject competing destinations before evaluating any source.
    deck["shared"][0]["outputPath"] = "generated/example/accounts/Account.java".into();
    fs::write(root.join("outputs.json"), deck.to_string()).unwrap();
    let err = generate(&projection, &config, root).unwrap_err();
    assert!(err.message.contains("Duplicate resolved output path 'src/generated/example/accounts/Account.java': java.sql.entity, manifest"), "{err}");
}

#[test]
fn replacement_deck_uses_its_own_conventions_and_accepts_overrides() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let config = json!({"java":{"enableExternalTemplates":true,"sql":{
        "templateDirectory":".","outputs":[{"sourceOutputDir":"src","testOutputDir":"test"}]
    }}});
    let mut base: Value =
        serde_json::from_slice(smithplates_codegen_core::asset("java/base_config.json").unwrap())
            .unwrap();
    base["namingStrategy"]["fileNames"]["suffix"] = ".custom".into();
    fs::write(root.join("base_config.json"), base.to_string()).unwrap();
    let deck = json!({"shared":[
        {"id":"default","artifactKind":"src","template":"default.txt",
         "binding":{"type":"service"},"outputPath":"old.txt"},
        {"id":"custom","overrides":"default","artifactKind":"src","template":"custom.txt",
         "binding":{"type":"service"},"outputPath":"{{serviceFileName}}"}
    ]});
    fs::write(root.join("outputs.json"), deck.to_string()).unwrap();
    fs::write(root.join("default.txt"), "default").unwrap();
    fs::write(root.join("custom.txt"), "{{ package }}").unwrap();
    assert!(
        generate(&model(), &config, root)
            .unwrap()
            .artifacts
            .is_empty()
    );
    let result = generate(&with_services(), &config, root).unwrap();
    assert_eq!(result.artifacts.len(), 2);
    for file in ["src/First.custom", "src/Second.custom"] {
        assert_eq!(result.artifacts[Path::new(file)], b"example");
    }
}

#[test]
fn composed_generation_checks_protected_includes_in_custom_templates() {
    use smithplates_codegen_core::{Generation, Strategy, external::Protection};
    use smithplates_jpa_java::Generator;
    use smithplates_sql_core::{
        Backend, model,
        planner::{Schema, Target},
        settings,
    };

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let deck = json!({"shared":[
        {"id":"report","artifactKind":"src","template":"report.txt",
         "binding":{"type":"once"},"outputPath":"report.txt"}
    ]});
    fs::write(root.join("outputs.json"), deck.to_string()).unwrap();
    fs::write(root.join("report.txt"), r#"{% include "header.txt" %}"#).unwrap();
    fs::write(root.join("header.txt"), "edited").unwrap();
    let config = settings::normalize_for::<Generator>(&json!({"java":{"enableExternalTemplates":true,"sql":{
        "additionalTemplatesDirectory":".","outputs":[{"sourceOutputDir":"src","testOutputDir":"test"}]
    }}})).unwrap();
    let projection = model::normalize(&with_services()).unwrap();
    let mut result = Generation::default();
    let schema = Schema::extract(&projection, &config["java"]["sql"], root, &mut result).unwrap();
    let target = Target {
        language: Generator::LANGUAGE,
        settings: &config["java"],
        root,
        strategy: &Strategy::new("java").unwrap(),
        asset: Generator::asset,
        include: |_, _| true,
        protection: Some(Protection {
            lookup: |key| (key == "header.txt").then_some(b"original"),
            reason: "protected include changed",
        }),
    };
    let mut generator = Generator::default();
    let err = schema
        .render(
            &target,
            smithplates_sql_core::Capabilities::for_backend::<Generator>(),
            &mut result,
            &mut None,
            |output, result, inspect| generator.render(output, result, inspect),
        )
        .unwrap_err();
    assert!(
        err.contains("header.txt: protected include changed"),
        "{err}"
    );
}

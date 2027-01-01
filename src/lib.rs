//! Generate Jakarta Persistence entities from a projected Smithy 2.0 JSON AST.
//! Use [`generate`] directly or register [`Generator`] with the SQL planner.
//! These interfaces are versioned with SQL core.

mod jpa;

#[doc(hidden)]
pub mod resources {
    include!(concat!(env!("OUT_DIR"), "/assets.rs"));
}

use serde_json::Value;
use smithplates_codegen_core::{
    Diagnostic, Generation,
    deck::{Artifact, Source},
    external::Interpreter,
    name, namespace,
    planner::Inspection,
};
use smithplates_sql_core::{Backend, Output};
use std::{collections::BTreeMap, path::Path};

/// Generate in memory using the language-keyed `java.sql` configuration.
/// Relative external template paths resolve against `root`.
pub fn generate(model: &Value, settings: &Value, root: &Path) -> Result<Generation, Diagnostic> {
    smithplates_sql_core::generate::<Generator>(model, settings, root)
}

/// Whether Java uses its bundled entity deck instead of a filesystem replacement.
/// Filesystem replacement decks retain their own base configuration and namespace defaults.
pub fn java_entities(settings: &Value) -> bool {
    classpath_sql(&settings["sql"])
}

fn classpath_sql(sql: &Value) -> bool {
    sql.is_object()
        && sql["templateDirectory"]
            .as_str()
            .is_none_or(|dir| dir.starts_with("classpath:"))
}

/// One generation shares Java class and package names across entries in each source root.
#[derive(Default)]
pub struct Generator {
    names: BTreeMap<String, jpa::Names>,
}

impl Backend for Generator {
    const LANGUAGE: &'static str = "java";

    fn asset(key: &str) -> Option<&'static [u8]> {
        resources::asset(key)
    }

    fn program_name() -> String {
        "smithplates-jpa-java".to_string()
    }

    fn standalone_shared_languages() -> &'static [(&'static str, &'static str)] {
        smithplates_sql_python_settings::STANDALONE_SHARED_LANGUAGES
    }

    fn standalone_diagnostics() -> Option<smithplates_sql_core::settings::Validation> {
        Some(smithplates_sql_python_settings::VALIDATION)
    }

    fn bundled_template(feature: &str) -> bool {
        feature == "db"
    }

    fn default_root_namespace(sql: &Value) -> Option<&'static str> {
        classpath_sql(sql).then_some("generated")
    }

    fn allows_service_less_output(settings: &Value) -> bool {
        java_entities(settings)
    }

    fn uses_bundled_strategy(settings: &Value) -> bool {
        java_entities(settings)
    }

    fn check_override(artifact: &Artifact, original: &Artifact) -> Result<(), String> {
        if artifact.id != original.id
            && original.id == "java.sql.entity"
            && matches!(original.source, Source::Bundled)
        {
            return Err(format!(
                "{}: overriding java.sql.entity is unsupported; entity jobs require a table context",
                artifact.id
            ));
        }
        Ok(())
    }

    fn render(
        &mut self,
        output: Output<'_>,
        result: &mut Generation,
        inspect: &mut Inspection<'_>,
    ) -> Result<(), String> {
        let plan = output.plan;
        let mut paths = BTreeMap::new();
        let mut jobs = Vec::new();
        let mut entities = Vec::new();
        for artifact in output.artifacts {
            if !matches!(artifact.source, Source::Bundled) {
                plan.jobs(artifact, &mut paths, &mut jobs)?;
                continue;
            }
            if artifact.template != "entity.ssp"
                || artifact.binding.kind != "model"
                || artifact.binding.group_by.is_some()
            {
                return Err(format!(
                    "unsupported bundled Java SQL template: {}",
                    artifact.template
                ));
            }
            // Service selection gates this entry. Each table gets one entity,
            // including tables that no selected operation references.
            let root = plan.entry["sourceOutputDir"]
                .as_str()
                .unwrap_or_default()
                .trim_end_matches('/');
            let names = self.names.entry(root.into()).or_default();
            for entity in jpa::entities(
                plan.model,
                output.ddl.tables(),
                plan.strategy,
                |ns| plan.package(ns),
                plan.section["postgres"]["enable"] == true,
            )? {
                if !artifact.binding.matches(&plan.model["shapes"][entity.id]) {
                    continue;
                }
                let file = artifact
                    .path
                    .replace("{{packageDir}}", &entity.package.replace('.', "/"))
                    .replace("{{modelFileName}}", &plan.strategy.file(name(entity.id)));
                let path = plan.destination(artifact.test, &file)?;
                names.register(&entity)?;
                if paths.insert(path.clone(), &artifact.id).is_some() {
                    return Err(format!("Duplicate resolved output path '{path}'"));
                }
                entities.push((path, entity));
            }
        }
        if inspect.is_none() {
            for (path, entity) in entities {
                result.insert(&path, entity.source()?.into_bytes())?;
            }
        }
        let mut programs = Interpreter::default();
        if let Some(protection) = output.protection {
            programs.protect(protection);
        }
        for (path, artifact, group) in jobs {
            let package = plan.package(namespace(&group.service.id));
            let view = plan.job_view(artifact, &group, &package);
            if let Some((wanted, contexts)) = inspect {
                if path == *wanted && matches!(artifact.source, Source::Template(_)) {
                    contexts.push(programs.inspect(&view)?);
                }
                continue;
            }
            let data = match &artifact.source {
                Source::Copy(bytes) => bytes.clone(),
                Source::Template(dir) => programs
                    .render(&view, dir)
                    .map_err(|e| format!("{}: {e}", artifact.id))?
                    .into_bytes(),
                Source::Bundled => unreachable!("bundled entities planned separately"),
            };
            result.insert(&path, data)?;
        }
        Ok(())
    }
}

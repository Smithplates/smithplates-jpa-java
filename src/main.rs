fn main() -> std::process::ExitCode {
    smithplates_sql_core::cli::run::<smithplates_jpa_java::Generator>(env!("CARGO_PKG_VERSION"))
}

fn main() {
    aurora_i18n_build::generate("common", "../../i18n")
        .expect("generating typed bindings for i18n/*/common.ftl");
}

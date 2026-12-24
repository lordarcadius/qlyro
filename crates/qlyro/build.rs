fn main() {
    glib_build_tools::compile_resources(&["data"], "data/qlyro.gresource.xml", "qlyro.gresource");
}

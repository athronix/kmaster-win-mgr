fn main() {
    wsys::init_logging();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = wsys::cli::run(&args);
    std::process::exit(code);
}
fn main() {
    std::process::exit(curio::server::run(std::env::args().skip(1).collect()));
}

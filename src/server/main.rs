fn main() {
    curio::core::system::process::share_memory();
    std::process::exit(curio::server::run(std::env::args().skip(1).collect()));
}

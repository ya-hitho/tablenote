fn main() {
    #[cfg(unix)]
    if std::env::args().nth(1).as_deref() == Some("mcp") {
        return tablenote::serve_mcp();
    }
    tablenote::start();
}

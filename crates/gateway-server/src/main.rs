//! Executable entrypoint for `gateway-server`.

use std::env;
use std::process;

use gateway_server::build_default_app;
use gateway_server::config::GatewayConfig;
use gateway_server::http::serve_blocking;

fn main() {
    let config = match GatewayConfig::from_env() {
        Ok(cfg) => cfg,
        Err(err) => {
            eprintln!("gateway-server configuration error: {}", err);
            process::exit(1);
        }
    };

    let check_only = env::args().any(|arg| arg == "--check-config");
    let listen_addr = config.gateway_listen_addr.clone();
    let app = build_default_app(config);

    if check_only {
        println!("{}", app.health_response().body);
        return;
    }

    eprintln!("gateway-server listening on {}", listen_addr);
    if let Err(err) = serve_blocking(app) {
        eprintln!("gateway-server fatal error: {}", err);
        process::exit(1);
    }
}

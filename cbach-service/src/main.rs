use cbach_engine::engine::create_engine;
use cbach_service::config::bind_from_env;
use cbach_service::service::{Service, ServiceTrait};

#[tokio::main]
async fn main() {
    // Resolve the bind address from CBACH_BIND (unset → listener default).
    let addr = match bind_from_env() {
        Ok(addr) => addr,
        Err(message) => {
            eprintln!("Configuration error: {}", message);
            std::process::exit(2);
        }
    };

    // The service orchestrates the program: it owns the coordination engine and
    // the socket listener, and runs until the listener stops.
    let service = Service::new(create_engine(), addr);
    match service.run().await {
        Ok(_) => println!("Exit"),
        Err(e) => eprintln!("Service error: {}", e),
    }
}

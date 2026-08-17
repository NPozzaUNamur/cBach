use cbach_bridge::bridge::Bridge;
use cbach_bridge::config::BridgeConfig;

#[tokio::main]
async fn main() {
    // The bridge has no useful default: without a parent and a forward list it
    // would carry nothing, so an unconfigured process is an error, not a no-op.
    let config = match BridgeConfig::from_env() {
        Ok(config) => config,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(2);
        }
    };

    match Bridge::new(config).run().await {
        Ok(()) => println!("Exit"),
        Err(error) => {
            eprintln!("Bridge error: {error}");
            std::process::exit(1);
        }
    }
}

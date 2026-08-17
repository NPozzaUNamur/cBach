use cbach_aggregator::aggregator::Aggregator;
use cbach_aggregator::config::AggregatorConfig;

#[tokio::main]
async fn main() {
    // Unlike the bridge, an unconfigured aggregator is perfectly runnable: it
    // waits on the default control blackboard for someone to give it work.
    let config = match AggregatorConfig::from_env() {
        Ok(config) => config,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(2);
        }
    };

    match Aggregator::new(config).run().await {
        Ok(()) => println!("Exit"),
        Err(error) => {
            eprintln!("Aggregator error: {error}");
            std::process::exit(1);
        }
    }
}

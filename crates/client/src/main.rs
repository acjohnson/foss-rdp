//! Minimal CLI client for smoke-testing a foss-rdp server.
//!
//! ```sh
//! cargo run -p foss-rdp-client -- 127.0.0.1:4891
//! ```
//!
//! Exercises the full control path: connect → handshake → three pings →
//! stream request (expected to report "not implemented yet" at scaffold
//! stage) → goodbye.

use foss_rdp_client::Client;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let addr = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "127.0.0.1:4891".to_string());

    println!("connecting to {addr} ...");
    let mut client = Client::connect(&addr, "foss-rdp-cli").await?;
    println!("connected to server '{}'", client.server_name);

    for i in 1..=3 {
        let rtt = client.ping().await?;
        println!("ping {i}: {rtt} ms");
    }

    match client.request_stream(0).await {
        Ok(()) => println!("stream started"),
        Err(err) => println!("stream request: {err}"),
    }

    client.bye().await?;
    println!("bye");
    Ok(())
}

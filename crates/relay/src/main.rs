//! docs/spec/sync/peers.yaml, Admitted; docs/spec/sync/relay.yaml, Served, Apart

mod admission;
mod error;

use std::net::SocketAddr;
use std::process::ExitCode;
use std::sync::Arc;

use convex::ConvexClient;
use iroh_base::RelayUrl;
use iroh_relay::http::ProtocolVersion;
use iroh_relay::server::{RelayConfig, RelayUrls, Server, ServerConfig};
use tokio::sync::watch;

use admission::Admission;
use error::Error;

#[tokio::main]
async fn main() -> ExitCode {
    match serve().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            report(&error);
            ExitCode::FAILURE
        }
    }
}

#[expect(clippy::print_stderr, reason = "a server reports why it stopped")]
fn report(error: &Error) {
    eprintln!("convex-embedded-relay: {error}");
}

async fn serve() -> Result<(), Error> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [deployment, bind, urls @ ..] = args.as_slice() else {
        return Err(Error::usage());
    };
    let bind: SocketAddr = bind.parse().map_err(|_| Error::usage())?;
    let urls = urls
        .iter()
        .map(|url| url.parse::<RelayUrl>().map_err(|_| Error::usage()))
        .collect::<Result<Vec<_>, _>>()?;
    let urls = RelayUrls::new(urls).map_err(|_| Error::usage())?;
    let client = ConvexClient::new(deployment)
        .await
        .map_err(|error| Error::convex(&error.to_string()))?;
    let (clients, registry) = watch::channel(None);
    let access = Arc::new(Admission::new(client, registry));
    let mut relay = RelayConfig::new(bind);
    relay.access = Arc::clone(&access) as _;
    relay.relay_urls = Some(urls);
    relay.min_protocol_version = ProtocolVersion::V3;
    let mut config = ServerConfig::default();
    config.relay = Some(relay);
    let mut server = Server::spawn(config)
        .await
        .map_err(|error| Error::spawn(&error.to_string()))?;
    let Some(service) = server.relay_service() else {
        return Err(Error::spawn("the relay service did not start"));
    };
    clients.send_replace(Some(service.clients().clone()));
    tokio::select! {
        ended = server.join() => {
            ended
                .map_err(|error| Error::spawn(&error.to_string()))?
                .map_err(|error| Error::spawn(&error.to_string()))
        }
        signal = tokio::signal::ctrl_c() => {
            signal.map_err(|error| Error::spawn(&error.to_string()))?;
            server.shutdown().await.map_err(|error| Error::spawn(&error.to_string()))
        }
    }
}

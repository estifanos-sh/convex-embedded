//! docs/spec/sync/peers.yaml, Admitted: each connection holds one subscription to
//! `embedded:listed(key)`, admitted on its first value `true` and closed by the first value that
//! is not, whether it arrives before the server registered the connection or after.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, PoisonError};

use convex::{ConvexClient, FunctionResult, Value};
use futures_util::StreamExt;
use iroh_base::EndpointId;
use iroh_relay::server::clients::Clients;
use iroh_relay::server::{Access, AccessControl, ClientRequest, ConnectionId};
use tokio::sync::watch;
use tokio::task::JoinHandle;

/// The application's export of the component's `listed` (`convex/embedded.ts`).
const LISTED: &str = "embedded:listed";

/// Where an admitted connection stands. Each wait ends on its event: a registration, a value of
/// the subscription, or the connection's end.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Standing {
    /// `on_connect` admitted it; the server has not registered it, so a disconnect cannot reach
    /// it yet.
    Admitted,
    Registered,
    /// Unlisted before its registration: the registration closes it.
    Revoked,
}

struct Connection {
    key: EndpointId,
    standing: Standing,
    watch: Option<JoinHandle<()>>,
}

type Connections = Arc<Mutex<HashMap<ConnectionId, Connection>>>;

pub(crate) struct Admission {
    client: ConvexClient,
    /// The server's clients, once it spawned; a connection waits for them before it is admitted.
    registry: watch::Receiver<Option<Clients>>,
    connections: Connections,
}

impl std::fmt::Debug for Admission {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Admission")
    }
}

impl Admission {
    pub(crate) fn new(client: ConvexClient, registry: watch::Receiver<Option<Clients>>) -> Self {
        Self {
            client,
            registry,
            connections: Arc::default(),
        }
    }

    fn clients(&self) -> Option<Clients> {
        self.registry.borrow().clone()
    }
}

fn listed(answer: Option<&FunctionResult>) -> bool {
    matches!(answer, Some(FunctionResult::Value(Value::Boolean(true))))
}

fn hex(key: &EndpointId) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut text = String::with_capacity(64);
    for byte in key.as_bytes() {
        text.push(char::from(DIGITS[usize::from(byte >> 4)]));
        text.push(char::from(DIGITS[usize::from(byte & 15)]));
    }
    text
}

/// The subscription answered `id`'s key unlisted: a registered connection closes now, and one
/// not yet registered at its registration.
fn revoke(connections: &Connections, clients: &Clients, id: ConnectionId) {
    let mut held = connections.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(connection) = held.get_mut(&id) else {
        return;
    };
    match connection.standing {
        Standing::Registered => {
            clients.disconnect(connection.key, Some(id));
        }
        Standing::Admitted => connection.standing = Standing::Revoked,
        Standing::Revoked => {}
    }
}

fn denied() -> Access {
    Access::Deny {
        reason: Some("the deployment's directory does not list this key".to_owned()),
    }
}

impl AccessControl for Admission {
    async fn on_connect(&self, request: &ClientRequest) -> Access {
        let key = request.endpoint_id();
        let id = request.connection_id();
        let Some(clients) = self
            .registry
            .clone()
            .wait_for(Option::is_some)
            .await
            .ok()
            .and_then(|clients| clients.clone())
        else {
            return denied();
        };
        let mut client = self.client.clone();
        let args = BTreeMap::from([("key".to_owned(), Value::String(hex(&key)))]);
        let Ok(mut subscription) = client.subscribe(LISTED, args).await else {
            return denied();
        };
        if !listed(subscription.next().await.as_ref()) {
            return denied();
        }
        self.connections
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(
                id,
                Connection {
                    key,
                    standing: Standing::Admitted,
                    watch: None,
                },
            );
        let connections = Arc::clone(&self.connections);
        let watch = tokio::spawn(async move {
            while let Some(answer) = subscription.next().await {
                if !listed(Some(&answer)) {
                    revoke(&connections, &clients, id);
                }
            }
        });
        if let Some(connection) = self
            .connections
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get_mut(&id)
        {
            connection.watch = Some(watch);
        }
        Access::Allow
    }

    fn on_registered(&self, endpoint_id: EndpointId, connection_id: ConnectionId) {
        let mut held = self
            .connections
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let Some(connection) = held.get_mut(&connection_id) else {
            return;
        };
        if connection.standing == Standing::Revoked {
            if let Some(clients) = self.clients() {
                clients.disconnect(endpoint_id, Some(connection_id));
            }
        } else {
            connection.standing = Standing::Registered;
        }
    }

    fn on_disconnect(&self, _endpoint_id: EndpointId, connection_id: ConnectionId) {
        let gone = self
            .connections
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&connection_id);
        if let Some(watch) = gone.and_then(|connection| connection.watch) {
            watch.abort();
        }
    }
}

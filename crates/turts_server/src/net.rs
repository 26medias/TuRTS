//! Lightyear server listener.
//!
//! The setup follows the networking spike (`spike_server`): one `Server` entity with a
//! `NetcodeServer` and a WebSocket endpoint, started with a `Start` trigger.

use std::net::SocketAddr;

use bevy::prelude::*;
use lightyear::netcode::NetcodeServer;
use lightyear::prelude::server::*;
use lightyear::prelude::*;
use turts_net_protocol::NET_PROTOCOL_VERSION;

/// The addresses that the server announces in its `LISTENING` line.
#[derive(Resource)]
pub struct Listening {
    pub http: SocketAddr,
    pub ws: SocketAddr,
    announced: bool,
}

/// Start the lightyear server in the first frame, and print `LISTENING` when the WebSocket
/// port is bound. `http` is the address that the HTTP socket really has (a `http_listen` with
/// port 0 is already resolved by the caller). A `ws` with port 0 is resolved here: the line
/// names the port that the transport bound.
pub fn install(app: &mut App, http: SocketAddr, ws: SocketAddr) {
    app.insert_resource(Listening {
        http,
        ws,
        announced: false,
    });
    app.add_systems(Startup, start);
    app.add_systems(Update, announce);
}

fn start(mut commands: Commands, listening: Res<Listening>) {
    spawn_lightyear_server(&mut commands, listening.ws);
}

/// Spawn the `Server` entity and trigger `Start`.
///
/// `server_addr_check` is off: the client's token names the address that the client dials,
/// and the bind address can differ. The server sets no timeout: with `Manual` tokens the
/// timeout comes from the token, and the client sets 10 s there (design 4.3).
pub fn spawn_lightyear_server(commands: &mut Commands, ws_addr: SocketAddr) {
    let entity = commands
        .spawn((
            LocalAddr(ws_addr),
            Server,
            NetcodeServer::new(NetcodeConfig {
                protocol_id: NET_PROTOCOL_VERSION as u64,
                private_key: [0u8; 32], // M1 placeholder; format open (spec 15)
                server_addr_check: false,
                ..Default::default()
            }),
            WebSocketEndpoint {
                config: ServerConfig::builder()
                    .with_bind_address(ws_addr)
                    .with_no_encryption(),
            },
        ))
        .id();
    commands.trigger(Start { entity });
}

/// The transport inserts `Linked` on the server entity when it has bound the port. `Started`
/// is added earlier, before the bind is complete, so it is not the readiness signal. The transport
/// also copies the address that it really bound onto the server entity (`LocalAddr`). When the
/// configured port is 0 the line waits for that copy, so that it never names port 0. The line is
/// printed once.
fn announce(
    servers: Query<&LocalAddr, (With<Server>, With<Linked>)>,
    mut listening: ResMut<Listening>,
) {
    if listening.announced {
        return;
    }
    let Some(bound) = servers.iter().next() else {
        return;
    };
    if bound.0.port() == 0 {
        return;
    }
    listening.announced = true;
    println!("LISTENING http={} ws={}", listening.http, bound.0);
}

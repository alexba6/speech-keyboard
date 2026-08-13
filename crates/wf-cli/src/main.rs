//! Binaire déclencheur lancé à chaque appui du raccourci clavier. Son temps de
//! démarrage est perçu comme de la latence : pas de chargement de config,
//! runtime tokio mono-thread plutôt que multi-thread.

mod shortcut;

use wf_ipc::protocol::{Request, Response};

#[tokio::main(flavor = "current_thread")]
async fn main() {
    wf_core::logging::init_logging();

    let command = std::env::args().nth(1);
    match command.as_deref() {
        Some("install-shortcut") => {
            let accelerator = std::env::args().nth(2);
            shortcut::print_gnome_install_instructions(accelerator.as_deref());
        }
        Some(name) => match parse_request(name) {
            Some(request) => run_request(request).await,
            None => {
                print_usage();
                std::process::exit(2);
            }
        },
        None => {
            print_usage();
            std::process::exit(2);
        }
    }
}

fn parse_request(name: &str) -> Option<Request> {
    Some(match name {
        "toggle" => Request::Toggle,
        "start" => Request::Start,
        "stop" => Request::Stop,
        "status" => Request::Status,
        "ping" => Request::Ping,
        "reload-config" => Request::ReloadConfig,
        _ => return None,
    })
}

async fn run_request(request: Request) {
    match wf_ipc::client::send_request(&request).await {
        Ok(response) => print_response(response),
        Err(err) => {
            eprintln!("erreur: {err}");
            std::process::exit(1);
        }
    }
}

fn print_response(response: Response) {
    match response {
        Response::State { state } => println!("état : {state:?}"),
        Response::Pong => println!("pong"),
        Response::Ok => println!("ok"),
        Response::Error { message } => {
            eprintln!("erreur du daemon: {message}");
            std::process::exit(1);
        }
    }
}

fn print_usage() {
    eprintln!("usage: speech-keyboard-cli <toggle|start|stop|status|ping|reload-config|install-shortcut>");
}

use serde::{Deserialize, Serialize};

use wf_core::events::DaemonState;

/// Requête IPC — une par ligne JSON. Chaque commande correspond à une action
/// sur le daemon.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "command", rename_all = "snake_case")]
pub enum Request {
    /// Démarre une session si le daemon est `Idle`, l'arrête sinon.
    Toggle,
    Start,
    Stop,
    Status,
    ReloadConfig,
    Ping,
}

/// Réponse IPC — une par ligne JSON, en miroir de la requête reçue.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Response {
    State { state: DaemonState },
    Pong,
    Ok,
    Error { message: String },
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL_REQUESTS: [Request; 6] = [
        Request::Toggle,
        Request::Start,
        Request::Stop,
        Request::Status,
        Request::ReloadConfig,
        Request::Ping,
    ];

    #[test]
    fn every_request_round_trips_through_json() {
        for request in ALL_REQUESTS {
            let json = serde_json::to_string(&request).expect("sérialisation");
            let decoded: Request = serde_json::from_str(&json).expect("désérialisation");
            assert_eq!(decoded, request, "aller-retour JSON pour {request:?}");
        }
    }

    #[test]
    fn request_tag_uses_snake_case_command_names() {
        assert_eq!(
            serde_json::to_string(&Request::ReloadConfig).unwrap(),
            r#"{"command":"reload_config"}"#
        );
        assert_eq!(
            serde_json::to_string(&Request::Toggle).unwrap(),
            r#"{"command":"toggle"}"#
        );
    }

    #[test]
    fn every_response_round_trips_through_json() {
        let responses = [
            Response::State {
                state: DaemonState::Idle,
            },
            Response::State {
                state: DaemonState::Recording,
            },
            Response::State {
                state: DaemonState::Transcribing,
            },
            Response::Pong,
            Response::Ok,
            Response::Error {
                message: "oups".to_string(),
            },
        ];
        for response in responses {
            let json = serde_json::to_string(&response).expect("sérialisation");
            let decoded: Response = serde_json::from_str(&json).expect("désérialisation");
            assert_eq!(decoded, response, "aller-retour JSON pour {response:?}");
        }
    }

    #[test]
    fn a_serialized_message_never_contains_a_literal_newline() {
        // Propriété nécessaire au protocole « une requête/réponse JSON par
        // ligne » : un retour à la ligne littéral dans le JSON casserait le
        // découpage en trames côté lecteur (`BufRead::read_line`).
        let response = Response::Error {
            message: "première ligne\nseconde ligne".to_string(),
        };
        let json = serde_json::to_string(&response).expect("sérialisation");
        assert!(
            !json.contains('\n'),
            "le JSON compact doit échapper les retours à la ligne: {json}"
        );
    }

    #[test]
    fn unknown_command_is_rejected_rather_than_silently_accepted() {
        assert!(serde_json::from_str::<Request>(r#"{"command":"explode"}"#).is_err());
    }
}

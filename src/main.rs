use miniflux_api::MinifluxApi;
use std::collections::HashMap;
use std::error::Error;
use std::fmt::Display;
use std::process::Command;
use tokio::time::{Duration, sleep, timeout};
use url::Url;
use zbus::export::ordered_stream::OrderedStreamExt;
use zbus::zvariant::Value;
use zbus::{Connection, proxy};

#[proxy(
    interface = "org.freedesktop.Notifications",
    default_service = "org.freedesktop.Notifications",
    default_path = "/org/freedesktop/Notifications"
)]
trait Notifications {
    fn notify(
        &self,
        app_name: &str,
        replaces_id: u32,
        app_icon: &str,
        summary: &str,
        body: &str,
        actions: &[&str],
        hints: &HashMap<&str, &Value<'_>>,
        expire_timeout: i32,
    ) -> zbus::Result<u32>;

    #[zbus(signal)]
    async fn action_invoked(&self, id: u32, action_key: String) -> zbus::Result<()>;
}

#[derive(Debug)]
enum CreationError {
    InvalidUrl,
    MissingToken,
}

impl Display for CreationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CreationError::InvalidUrl => write!(f, "Please provide a valid url as first argument"),
            CreationError::MissingToken => {
                write!(f, "Please provide an access token as second argument")
            }
        }
    }
}

impl Error for CreationError {}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn Error>> {
    let mut args = std::env::args();
    if args.len() == 1 {
        println!("Usage : miniflux-notify <server_url> <access_token> [check_interval=300]");
        return Ok(());
    }
    let url = args
        .nth(1)
        .and_then(|s| Url::parse(&s).ok())
        .ok_or_else(|| {
            let err = CreationError::InvalidUrl;
            eprintln!("{err}");
            err
        })?;
    let token = args.next().ok_or_else(|| {
        let err = CreationError::MissingToken;
        eprintln!("{err}");
        err
    })?;
    let check_interval = args
        .next()
        .and_then(|s| str::parse::<u64>(&s).ok())
        .unwrap_or(5 * 60);
    let connection = Connection::session().await?;
    let proxy = NotificationsProxy::new(&connection).await?;
    let client = reqwest::Client::new();
    let miniflux_client = MinifluxApi::new_from_token(&url, token);
    let mut action_invoked = proxy.receive_action_invoked().await?;
    loop {
        match miniflux_client
            .get_entries(
                Some(miniflux_api::models::EntryStatus::Unread),
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                &client,
            )
            .await
        {
            Ok(entries) => {
                if !entries.is_empty() {
                    let id = proxy
                        .notify(
                            "miniflux-notifier",
                            0,
                            "message",
                            "Miniflux",
                            &format!("You have {} unread RSS entries", entries.len()),
                            &["default", "open"],
                            &HashMap::new(),
                            0,
                        )
                        .await?;
                    while let Ok(Some(signal)) =
                        timeout(Duration::from_secs(20), action_invoked.next()).await
                    {
                        let args = signal.args()?;
                        if args.id == id
                            && let Err(e) = Command::new("xdg-open").arg(url.as_str()).output()
                        {
                            eprintln!("Error trying to open feed in browser : {e}");
                        }
                    }
                }
            }
            Err(e) => {
                eprintln!("Error fetching RSS entries : {e}");
            }
        }
        sleep(Duration::from_secs(check_interval - 20)).await;
    }
}

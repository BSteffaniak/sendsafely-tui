//! Browser sign-in end to end over real HTTP against a local fake
//! SendSafely (authorization server + API), on the switchy runtime.

use std::collections::BTreeMap;
use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};

use sendsafely_tui_config::{AuthMethod, Config, Profile};
use sendsafely_tui_engine::oauth::encode_tokens;
use sendsafely_tui_engine::{EngineError, Session, begin_browser_login, ensure_device};
use sendsafely_tui_secrets::{MemoryStore, SecretKind, SecretStore};

struct Request {
    method: String,
    path: String,
    headers: BTreeMap<String, String>,
    body: String,
}

fn read_request(stream: &mut TcpStream) -> Option<Request> {
    let mut reader = BufReader::new(stream.try_clone().ok()?);
    let mut first = String::new();
    reader.read_line(&mut first).ok()?;
    let mut parts = first.split_whitespace();
    let method = parts.next()?.to_owned();
    let path = parts.next()?.to_owned();
    let mut headers = BTreeMap::new();
    loop {
        let mut line = String::new();
        reader.read_line(&mut line).ok()?;
        let line = line.trim_end();
        if line.is_empty() {
            break;
        }
        if let Some((k, v)) = line.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_owned());
        }
    }
    let len: usize = headers
        .get("content-length")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let mut body = vec![0; len];
    reader.read_exact(&mut body).ok()?;
    Some(Request {
        method,
        path,
        headers,
        body: String::from_utf8_lossy(&body).into_owned(),
    })
}

fn respond(stream: &mut TcpStream, status: &str, extra: &str, body: &str) {
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n{extra}\r\n{body}",
        body.len()
    );
}

/// Starts the fake server; returns its base URL and a log of requests.
fn fake_sendsafely(reject_client: bool) -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    let log = Arc::new(Mutex::new(Vec::new()));
    let (b, l) = (base.clone(), Arc::clone(&log));
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let Some(req) = read_request(&mut stream) else {
                continue;
            };
            l.lock()
                .unwrap()
                .push(format!("{} {}", req.method, req.path));
            let bearer = req
                .headers
                .get("authorization")
                .cloned()
                .unwrap_or_default();
            match (req.method.as_str(), req.path.split('?').next().unwrap()) {
                ("GET", "/.well-known/oauth-authorization-server") => respond(
                    &mut stream,
                    "200 OK",
                    "",
                    &format!(
                        r#"{{"issuer":"{b}","authorization_endpoint":"{b}/oauth/authorize","token_endpoint":"{b}/oauth/token","revocation_endpoint":"{b}/oauth/revoke","code_challenge_methods_supported":["S256"],"grant_types_supported":["authorization_code","refresh_token"],"authorization_response_iss_parameter_supported":true,"client_id_metadata_document_supported":true}}"#
                    ),
                ),
                ("GET", "/oauth/authorize") if reject_client => respond(
                    &mut stream,
                    "400 Bad Request",
                    "",
                    r#"{"error":"invalid_client","error_description":"Unknown or revoked client"}"#,
                ),
                ("GET", "/oauth/authorize") => respond(
                    &mut stream,
                    "302 Found",
                    &format!("Location: {b}/login\r\n"),
                    "",
                ),
                ("GET", "/login") => respond(&mut stream, "200 OK", "", "<html>sign in</html>"),
                ("POST", "/oauth/token") => {
                    assert!(
                        req.body.contains("grant_type=authorization_code"),
                        "{}",
                        req.body
                    );
                    assert!(req.body.contains("code=THE-CODE"));
                    assert!(req.body.contains("code_verifier="));
                    respond(
                        &mut stream,
                        "200 OK",
                        "",
                        r#"{"access_token":"AT1","refresh_token":"RT1","expires_in":3600,"token_type":"Bearer","scope":"api:read api:write offline_access"}"#,
                    );
                }
                ("GET", "/api/v2.0/user/") if bearer == "Bearer AT1" => {
                    respond(
                        &mut stream,
                        "200 OK",
                        "",
                        r#"{"response":"SUCCESS","email":"me@acme.test"}"#,
                    );
                }
                ("PUT", "/api/v2.0/public-key/") if bearer == "Bearer AT1" => respond(
                    &mut stream,
                    "403 Forbidden",
                    "WWW-Authenticate: Bearer error=\"insufficient_scope\"\r\n",
                    "",
                ),
                _ => respond(
                    &mut stream,
                    "401 Unauthorized",
                    "WWW-Authenticate: Bearer error=\"invalid_token\"\r\n",
                    "",
                ),
            }
        }
    });
    (base, log)
}

#[test]
fn browser_sign_in_end_to_end() {
    let (base, log) = fake_sendsafely(false);
    let runtime = switchy_async::Builder::new().build().unwrap();
    runtime.block_on(async {
        let mut profile = Profile::new(&base);
        profile.oauth_issuer = Some(base.clone());
        profile.oauth_client_id = Some("https://client.example/ssafe.json".into());

        // Paste mode: no listener; the user copies the redirected address.
        let pending = begin_browser_login(&profile, false).await.unwrap();
        let url = url::Url::parse(&pending.url()).unwrap();
        let q: BTreeMap<String, String> = url.query_pairs().into_owned().collect();
        assert_eq!(q["code_challenge_method"], "S256");
        assert_eq!(q["resource"], base);
        assert_eq!(q["client_id"], "https://client.example/ssafe.json");
        let redirect = format!(
            "{}?code=THE-CODE&state={}&iss={}",
            q["redirect_uri"],
            q["state"],
            url::form_urlencoded::byte_serialize(base.as_bytes()).collect::<String>()
        );
        let login = pending.complete_with_redirect(&redirect).await.unwrap();
        assert_eq!(login.user.email, "me@acme.test");

        // A forged state is rejected.
        let pending = begin_browser_login(&profile, false).await.unwrap();
        assert!(
            pending
                .complete_with_redirect("?code=THE-CODE&state=forged")
                .await
                .is_err()
        );

        // Persist, reopen as a session, and try to trust this device.
        let store: Arc<dyn SecretStore> = Arc::new(MemoryStore::default());
        store
            .set(
                "work",
                SecretKind::OAuthTokens,
                &encode_tokens(&login.tokens),
            )
            .unwrap();
        profile.auth = AuthMethod::Oauth;
        let mut config = Config::default();
        config.profiles.insert("work".into(), profile);
        let mut session = Session::open(&config, Some("work"), Arc::clone(&store)).unwrap();
        assert!(session.is_oauth());
        assert_eq!(
            session.client.user_info().await.unwrap().email,
            "me@acme.test"
        );
        let err = ensure_device(&mut session, store.as_ref())
            .await
            .unwrap_err();
        assert!(matches!(err, EngineError::DeviceNeedsApiKey), "{err:?}");
    });
    let log = log.lock().unwrap().clone();
    assert!(
        log.iter().any(|l| l == "PUT /api/v2.0/public-key/"),
        "device registration attempted: {log:?}"
    );
}

#[test]
fn rejected_client_fails_fast_before_the_browser() {
    let (base, log) = fake_sendsafely(true);
    let runtime = switchy_async::Builder::new().build().unwrap();
    let err = runtime.block_on(async {
        let mut profile = Profile::new(&base);
        profile.oauth_issuer = Some(base.clone());
        begin_browser_login(&profile, true).await.unwrap_err()
    });
    assert!(
        matches!(&err, EngineError::BrowserSignInUnavailable(why) if why == "Unknown or revoked client"),
        "{err:?}"
    );
    assert!(
        log.lock()
            .unwrap()
            .iter()
            .any(|l| l.starts_with("GET /oauth/authorize?"))
    );
}

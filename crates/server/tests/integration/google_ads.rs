//! The Google Ads adapter against a fake Google on localhost: its OAuth
//! token endpoint and the Google Ads API's REST interface, answering in the
//! documented shapes. Nothing was captured from the live API.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use axum::extract::{Form, Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use campaigen_server::ads::google_ads::{GoogleAds, GoogleAdsEndpoints};
use campaigen_server::ads::{
    AdCampaign, AdPlatform, AdPlatformError, BudgetChange, BudgetChangeError, ConnectedAdAccount,
    DailyCost, PlatformBudget,
};
use campaigen_server::channels::connections::ConnectionError;
use campaigen_server::channels::google_consent::ConsentEndpoints;
use campaigen_server::channels::grant::{GrantKey, OAuthClient};
use campaigen_server::money::Currency;
use serde_json::{Value, json};
use time::macros::date;
use url::Url;

const KEY: &str = "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8=";
const REFRESH_TOKEN: &str = "1//refresh-token-from-consent";

/// One request to a customer's search, as the fake saw it.
#[derive(Debug, Clone, PartialEq)]
struct Search {
    customer: String,
    manager: Option<String>,
    body: Value,
}

/// How the fake answers a search.
type Answer = (StatusCode, Value);

#[derive(Default)]
struct Google {
    /// The accounts the member opens directly.
    accessible: Vec<&'static str>,
    /// The answers to each customer's searches, in order.
    answers: HashMap<&'static str, Vec<Answer>>,
    grant_revoked: bool,
    searches: Vec<Search>,
    /// The answer to a budget change; success when none is set.
    mutation: Option<Answer>,
    mutations: Vec<Value>,
}

type Shared = Arc<Mutex<Google>>;

async fn token(
    State(google): State<Shared>,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    if form["grant_type"] == "refresh_token" {
        assert_eq!(form["refresh_token"], REFRESH_TOKEN);
        if google.lock().unwrap().grant_revoked {
            let refusal = json!({ "error": "invalid_grant" });
            return (StatusCode::BAD_REQUEST, Json(refusal)).into_response();
        }
    }
    Json(json!({
        "access_token": "access", "expires_in": 3599, "refresh_token": REFRESH_TOKEN,
        "scope": "https://www.googleapis.com/auth/adwords", "token_type": "Bearer"
    }))
    .into_response()
}

async fn accessible(State(google): State<Shared>, headers: HeaderMap) -> Json<Value> {
    assert_eq!(headers["authorization"], "Bearer access");
    let names: Vec<String> = google
        .lock()
        .unwrap()
        .accessible
        .iter()
        .map(|id| format!("customers/{id}"))
        .collect();
    Json(json!({ "resourceNames": names }))
}

async fn search(
    State(google): State<Shared>,
    Path((customer, method)): Path<(String, String)>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    assert_eq!(headers["authorization"], "Bearer access");
    let mut google = google.lock().unwrap();
    if method == "campaignBudgets:mutate" {
        google.mutations.push(body);
        let (status, answer) = google.mutation.take().unwrap_or_else(|| {
            page(json!({ "results": [{ "resourceName": "customers/11/campaignBudgets/7" }] }))
        });
        return (status, Json(answer)).into_response();
    }
    assert_eq!(method, "googleAds:search");
    let answer = google
        .answers
        .get_mut(customer.as_str())
        .filter(|answers| !answers.is_empty())
        .unwrap_or_else(|| panic!("no answer left for {customer}: {body}"))
        .remove(0);
    google.searches.push(Search {
        customer,
        manager: headers
            .get("login-customer-id")
            .map(|value| value.to_str().unwrap().to_owned()),
        body,
    });
    (answer.0, Json(answer.1)).into_response()
}

async fn start(google: Google) -> (Shared, GoogleAds) {
    let shared = Arc::new(Mutex::new(google));
    let router = Router::new()
        .route("/token", post(token))
        .route("/v26/customers:listAccessibleCustomers", get(accessible))
        .route("/v26/customers/{customer}/{method}", post(search))
        .with_state(Arc::clone(&shared));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let platform = GoogleAds::new(
        reqwest::Client::new(),
        GoogleAdsEndpoints {
            consent: ConsentEndpoints {
                authorization: Url::parse("https://accounts.test/auth").unwrap(),
                token: base.join("token").unwrap(),
            },
            api: base.join("v26/").unwrap(),
        },
        OAuthClient {
            id: "client-id".to_owned(),
            secret: "client-secret".to_owned(),
            redirect_url: Url::parse("https://campaigen.test/ads/callback").unwrap(),
        },
        GrantKey::from_base64(KEY).unwrap(),
    );
    (shared, platform)
}

/// What Google says about account `id`, leaving out false as it does.
fn account(id: &str, name: &str, manager: bool) -> Value {
    let mut account =
        json!({ "id": id, "descriptiveName": name, "currencyCode": "SEK", "timeZone": "UTC" });
    if manager {
        account["manager"] = json!(true);
    }
    account
}

fn page(page: Value) -> Answer {
    (StatusCode::OK, page)
}

fn customer(id: &str, name: &str, manager: bool) -> Answer {
    page(json!({ "results": [{ "customer": account(id, name, manager) }] }))
}

fn refusal(status: StatusCode, kind: &str, code: &str) -> Answer {
    (
        status,
        json!({
            "code": 7,
            "message": "The caller does not have permission",
            "details": [{
                "@type": "type.googleapis.com/google.ads.googleads.v26.errors.GoogleAdsFailure",
                "errors": [{ "errorCode": { kind: code }, "message": "No." }],
                "requestId": "r"
            }]
        }),
    )
}

async fn connect(platform: &GoogleAds) -> Result<Vec<ConnectedAdAccount>, ConnectionError> {
    let consent = platform.start_connection().unwrap();
    platform
        .finish_connection("the-code".to_owned(), consent.secret)
        .await
}

fn ids(accounts: &[ConnectedAdAccount]) -> Vec<&str> {
    accounts
        .iter()
        .map(|account| account.external_id.as_str())
        .collect()
}

/// The grant of account 11, which the member opens directly.
async fn direct_grant(platform: &GoogleAds) -> String {
    connect(platform).await.unwrap().remove(0).grant
}

fn direct() -> Google {
    Google {
        accessible: vec!["11"],
        answers: HashMap::from([("11", vec![customer("11", "Aeriasong", false)])]),
        ..Google::default()
    }
}

#[tokio::test]
async fn the_consent_asks_for_google_ads() {
    let (_, platform) = start(Google::default()).await;

    let consent = platform.start_connection().unwrap();

    let query: HashMap<String, String> = consent.redirect_url.query_pairs().into_owned().collect();
    assert_eq!(query["scope"], "https://www.googleapis.com/auth/adwords");
    assert_eq!(query["redirect_uri"], "https://campaigen.test/ads/callback");
}

#[tokio::test]
async fn a_consent_reaches_direct_accounts_and_the_clients_of_managers_once_each() {
    let clients = json!({ "results": [
        { "customerClient": account("90", "Agency", true) },
        { "customerClient": account("11", "Aeriasong", false) },
        { "customerClient": account("12", "", false) }
    ]});
    let (google, platform) = start(Google {
        accessible: vec!["90", "11"],
        answers: HashMap::from([
            ("90", vec![customer("90", "Agency", true), page(clients)]),
            ("11", vec![customer("11", "Aeriasong", false)]),
        ]),
        ..Google::default()
    })
    .await;

    let accounts = connect(&platform).await.unwrap();

    assert_eq!(ids(&accounts), ["11", "12"]);
    assert_eq!(accounts[0].name, "Aeriasong");
    assert_eq!(accounts[0].currency.as_str(), "SEK");
    assert_eq!(accounts[1].name, "Account 12");
    assert!(!accounts[0].grant.contains(REFRESH_TOKEN));
    let through: Vec<Option<String>> = google
        .lock()
        .unwrap()
        .searches
        .iter()
        .map(|search| search.manager.clone())
        .collect();
    assert_eq!(through, [None, None, Some("90".to_owned())]);
}

#[tokio::test]
async fn accounts_google_refuses_to_read_are_left_out() {
    let mut google = direct();
    google.accessible = vec!["9", "10", "90", "11"];
    let refused = |code| refusal(StatusCode::FORBIDDEN, "authorizationError", code);
    google
        .answers
        .insert("9", vec![refused("CUSTOMER_NOT_ENABLED")]);
    google.answers.insert(
        "10",
        vec![refused("CLOUD_PROJECT_NOT_APPROVED_FOR_PRODUCTION")],
    );
    google.answers.insert(
        "90",
        vec![
            customer("90", "Agency", true),
            refused("USER_PERMISSION_DENIED"),
        ],
    );
    let (_, platform) = start(google).await;

    let accounts = connect(&platform).await.unwrap();

    assert_eq!(ids(&accounts), ["11"]);
}

#[tokio::test]
async fn a_consent_that_reaches_no_account_connects_nothing() {
    let (_, platform) = start(Google::default()).await;

    assert!(connect(&platform).await.is_err());
}

#[tokio::test]
async fn a_project_without_production_access_connects_nothing_and_says_why() {
    let mut google = direct();
    google.answers.insert(
        "11",
        vec![refusal(
            StatusCode::FORBIDDEN,
            "authorizationError",
            "CLOUD_PROJECT_NOT_APPROVED_FOR_PRODUCTION",
        )],
    );
    let (_, platform) = start(google).await;

    let refused = connect(&platform).await.unwrap_err();

    assert!(
        refused
            .to_string()
            .contains("CLOUD_PROJECT_NOT_APPROVED_FOR_PRODUCTION"),
        "{refused}"
    );
}

#[tokio::test]
async fn costs_are_read_per_campaign_and_day_across_pages() {
    let (google, platform) = start(direct()).await;
    let grant = direct_grant(&platform).await;
    let row = |day: &str, micros: &str| {
        json!({
            "campaign": { "resourceName": "customers/11/campaigns/5", "id": "5" },
            "segments": { "date": day },
            "metrics": { "costMicros": micros }
        })
    };
    google.lock().unwrap().answers.insert(
        "11",
        vec![
            page(json!({ "results": [row("2026-12-01", "12340000")], "nextPageToken": "p2" })),
            page(json!({ "results": [row("2026-12-02", "5000")] })),
        ],
    );

    let costs = platform
        .daily_costs("11", &grant, date!(2026 - 12 - 01), date!(2026 - 12 - 07))
        .await
        .unwrap();

    let cost = |day, cost_micros| DailyCost {
        campaign_id: "5".to_owned(),
        day,
        cost_micros,
    };
    assert_eq!(
        costs,
        [
            cost(date!(2026 - 12 - 01), 12_340_000),
            cost(date!(2026 - 12 - 02), 5_000)
        ]
    );
    let google = google.lock().unwrap();
    let [.., first, second] = google.searches.as_slice() else {
        panic!("two pages are read")
    };
    let query = first.body["query"].as_str().unwrap();
    assert!(
        query.ends_with("segments.date BETWEEN '2026-12-01' AND '2026-12-07'"),
        "{query}"
    );
    assert_eq!(first.body.get("pageToken"), None);
    assert_eq!(second.body, json!({ "query": query, "pageToken": "p2" }));
}

#[tokio::test]
async fn an_accounts_campaigns_are_listed_with_their_budgets_without_deleted_ones() {
    let (google, platform) = start(direct()).await;
    let grant = direct_grant(&platform).await;
    google.lock().unwrap().answers.insert(
        "11",
        vec![page(json!({ "results": [
            campaign_row(&daily("50000000")),
            campaign_row(&json!({
                "resourceName": "customers/11/campaignBudgets/8", "amountMicros": "50000000",
                "explicitlyShared": true, "period": "DAILY"
            })),
            campaign_row(&json!({
                "resourceName": "customers/11/campaignBudgets/9", "period": "CUSTOM_PERIOD"
            }))
        ]}))],
    );

    let campaigns = platform.campaigns("11", &grant).await.unwrap();

    let launch = |budget| AdCampaign {
        campaign_id: "5".to_owned(),
        name: "Launch".to_owned(),
        running: true,
        budget,
    };
    assert_eq!(
        campaigns,
        [
            launch(PlatformBudget::Daily { micros: 50_000_000 }),
            launch(PlatformBudget::Shared),
            launch(PlatformBudget::Total)
        ]
    );
    let google = google.lock().unwrap();
    let query = google.searches.last().unwrap().body["query"]
        .as_str()
        .unwrap();
    assert!(query.ends_with("campaign.status != 'REMOVED'"), "{query}");
}

#[tokio::test]
async fn a_cost_google_leaves_out_is_zero() {
    let (google, platform) = start(direct()).await;
    let grant = direct_grant(&platform).await;
    let row = |metrics: Value| {
        let mut row = json!({
            "campaign": { "id": "5" }, "segments": { "date": "2026-12-01" }
        });
        if !metrics.is_null() {
            row["metrics"] = metrics;
        }
        row
    };
    google.lock().unwrap().answers.insert(
        "11",
        vec![page(
            json!({ "results": [row(json!({})), row(Value::Null)] }),
        )],
    );

    let costs = platform
        .daily_costs("11", &grant, date!(2026 - 12 - 01), date!(2026 - 12 - 01))
        .await
        .unwrap();

    let micros: Vec<i64> = costs.iter().map(|cost| cost.cost_micros).collect();
    assert_eq!(micros, [0, 0]);
}

#[tokio::test]
async fn losing_permission_for_an_account_is_reported_as_revoked() {
    let (google, platform) = start(direct()).await;
    let grant = direct_grant(&platform).await;
    google.lock().unwrap().answers.insert(
        "11",
        vec![refusal(
            StatusCode::FORBIDDEN,
            "authorizationError",
            "USER_PERMISSION_DENIED",
        )],
    );

    let refused = platform
        .daily_costs("11", &grant, date!(2026 - 12 - 01), date!(2026 - 12 - 01))
        .await;

    assert!(
        matches!(refused, Err(AdPlatformError::Revoked)),
        "{refused:?}"
    );
}

#[tokio::test]
async fn a_managers_client_is_read_through_the_manager() {
    let clients = json!({ "results": [{ "customerClient": account("12", "Client", false) }] });
    let (google, platform) = start(Google {
        accessible: vec!["90"],
        answers: HashMap::from([
            ("90", vec![customer("90", "Agency", true), page(clients)]),
            ("12", vec![page(json!({}))]),
        ]),
        ..Google::default()
    })
    .await;
    let client = connect(&platform).await.unwrap().remove(0);

    let costs = platform
        .daily_costs(
            &client.external_id,
            &client.grant,
            date!(2026 - 12 - 01),
            date!(2026 - 12 - 01),
        )
        .await
        .unwrap();

    assert_eq!(costs, []);
    let google = google.lock().unwrap();
    let last = google.searches.last().unwrap();
    assert_eq!(last.customer, "12");
    assert_eq!(last.manager.as_deref(), Some("90"));
}

#[tokio::test]
async fn a_grant_google_no_longer_accepts_is_reported_as_revoked() {
    let (google, platform) = start(direct()).await;
    let grant = direct_grant(&platform).await;
    let read = || platform.daily_costs("11", &grant, date!(2026 - 12 - 01), date!(2026 - 12 - 01));
    // Google's other APIs put the refusal in an `error` envelope.
    let (status, body) = refusal(
        StatusCode::UNAUTHORIZED,
        "authenticationError",
        "OAUTH_TOKEN_REVOKED",
    );
    google
        .lock()
        .unwrap()
        .answers
        .insert("11", vec![(status, json!({ "error": body }))]);

    let refused = read().await;
    google.lock().unwrap().grant_revoked = true;
    let not_refreshed = read().await;

    assert!(
        matches!(refused, Err(AdPlatformError::Revoked)),
        "{refused:?}"
    );
    assert!(
        matches!(not_refreshed, Err(AdPlatformError::Revoked)),
        "{not_refreshed:?}"
    );
}

fn daily(micros: &str) -> Value {
    json!({
        "resourceName": "customers/11/campaignBudgets/7", "amountMicros": micros,
        "explicitlyShared": false, "period": "DAILY"
    })
}

fn campaign_row(budget: &Value) -> Value {
    json!({
        "campaign": { "id": "5", "name": "Launch", "status": "ENABLED", "primaryStatus": "ELIGIBLE" },
        "campaignBudget": budget
    })
}

/// Asks for a change from 50 to 80 kronor a day while Google says the ad
/// campaign has `budget`, answering the change itself with `mutation`.
async fn change(
    budget: &Value,
    mutation: Option<Answer>,
) -> (Shared, Result<(), BudgetChangeError>) {
    let (google, platform) = start(direct()).await;
    let grant = direct_grant(&platform).await;
    {
        let mut google = google.lock().unwrap();
        google.answers.insert(
            "11",
            vec![page(json!({ "results": [campaign_row(budget)] }))],
        );
        google.mutation = mutation;
    }
    let changed = platform
        .change_daily_budget(
            "11",
            &grant,
            BudgetChange {
                campaign_id: "5",
                currency: &Currency::parse("SEK").unwrap(),
                from_minor: 5_000,
                to_minor: 8_000,
            },
        )
        .await;
    (google, changed)
}

#[tokio::test]
async fn a_daily_budget_is_changed_to_the_new_amount() {
    let (google, changed) = change(&daily("50000000"), None).await;

    changed.unwrap();
    let query = google.lock().unwrap().searches.last().unwrap().body["query"].clone();
    assert!(
        query
            .as_str()
            .unwrap()
            .ends_with("campaign.id = 5 AND campaign.status != 'REMOVED'"),
        "{query}"
    );
    assert_eq!(
        google.lock().unwrap().mutations,
        [json!({ "operations": [{
            "updateMask": "amount_micros",
            "update": {
                "resourceName": "customers/11/campaignBudgets/7", "amountMicros": "80000000"
            }
        }]})]
    );
}

#[tokio::test]
async fn a_budget_that_is_the_new_one_already_is_left_alone() {
    let (google, changed) = change(&daily("80000000"), None).await;

    changed.unwrap();
    assert_eq!(google.lock().unwrap().mutations, [] as [Value; 0]);
}

#[tokio::test]
async fn a_budget_that_moved_or_is_not_the_campaigns_own_is_not_changed() {
    let mut shared = daily("50000000");
    shared["explicitlyShared"] = json!(true);
    let mut total = daily("50000000");
    total["period"] = json!("CUSTOM_PERIOD");

    let (moved_google, moved) = change(&daily("60000000"), None).await;
    let (shared_google, shared) = change(&shared, None).await;
    let (total_google, total) = change(&total, None).await;

    assert!(
        matches!(moved, Err(BudgetChangeError::Outdated)),
        "{moved:?}"
    );
    assert!(
        matches!(shared, Err(BudgetChangeError::Refused(_))),
        "{shared:?}"
    );
    assert!(
        matches!(total, Err(BudgetChangeError::Refused(_))),
        "{total:?}"
    );
    for google in [moved_google, shared_google, total_google] {
        assert_eq!(google.lock().unwrap().mutations, [] as [Value; 0]);
    }
}

#[tokio::test]
async fn a_change_google_refuses_is_told_apart_from_one_it_did_not_confirm() {
    let refused = refusal(
        StatusCode::BAD_REQUEST,
        "campaignBudgetError",
        "BUDGET_BELOW_PER_DAY_MINIMUM",
    );
    let lost = refusal(
        StatusCode::FORBIDDEN,
        "authorizationError",
        "USER_PERMISSION_DENIED",
    );
    let broken = (StatusCode::INTERNAL_SERVER_ERROR, json!({}));

    let (_, refused) = change(&daily("50000000"), Some(refused)).await;
    let (_, lost) = change(&daily("50000000"), Some(lost)).await;
    let (_, broken) = change(&daily("50000000"), Some(broken)).await;

    assert!(
        matches!(&refused, Err(BudgetChangeError::Refused(why)) if why.contains("BELOW_PER_DAY")),
        "{refused:?}"
    );
    assert!(matches!(lost, Err(BudgetChangeError::Revoked)), "{lost:?}");
    assert!(
        matches!(broken, Err(BudgetChangeError::Unconfirmed(_))),
        "{broken:?}"
    );
}

#[tokio::test]
async fn only_an_ad_campaign_that_is_enabled_and_within_its_dates_runs() {
    let (google, platform) = start(direct()).await;
    let grant = direct_grant(&platform).await;
    let statuses = [
        ("ENABLED", "ELIGIBLE"),
        ("ENABLED", "LIMITED"),
        ("ENABLED", "ENDED"),
        ("ENABLED", "PENDING"),
        ("PAUSED", "PAUSED"),
    ];
    let rows: Vec<Value> = statuses
        .iter()
        .map(|(status, primary)| {
            let mut row = campaign_row(&daily("50000000"));
            row["campaign"]["status"] = json!(status);
            row["campaign"]["primaryStatus"] = json!(primary);
            row
        })
        .collect();
    google
        .lock()
        .unwrap()
        .answers
        .insert("11", vec![page(json!({ "results": rows }))]);

    let campaigns = platform.campaigns("11", &grant).await.unwrap();

    let running: Vec<bool> = campaigns.iter().map(|campaign| campaign.running).collect();
    assert_eq!(running, [true, true, false, false, false]);
}

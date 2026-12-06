use std::collections::HashSet;
use std::path::Path;
use std::sync::LazyLock;
use std::time::{Duration, SystemTime};

use base64::Engine;
use chrono::{DateTime, Local, Utc};
use regex::Regex;
use serde_json::{json, Value};

use super::now_iso;
use super::types::{
    ConfluenceSpace, IntegrationConnection, JiraProject, SyncMode, WorkItem, WorkSource,
    WorkSyncResult,
};

pub type ProgressFn<'a> = &'a (dyn Fn(i64, Option<i64>, &str) -> Result<(), String> + Send + Sync);

pub struct ConnectorContext<'a> {
    pub connection: Option<IntegrationConnection>,
    pub token: Option<String>,
    pub last_sync_at: Option<String>,
    pub mode: SyncMode,
    pub days: Option<i64>,
    pub on_progress: Option<ProgressFn<'a>>,
}

impl ConnectorContext<'_> {
    fn progress(&self, current: i64, total: Option<i64>, message: &str) -> Result<(), String> {
        match self.on_progress {
            Some(cb) => cb(current, total, message),
            None => Ok(()),
        }
    }
}

pub struct ConnectorOutput {
    pub items: Vec<WorkItem>,
    pub cursor: Option<String>,
    pub message: Option<String>,
}

fn date_string_days_ago(days: i64) -> String {
    (Local::now().date_naive() - chrono::Duration::days(days))
        .format("%Y-%m-%d")
        .to_string()
}

// Threshold date (YYYY-MM-DD) for an updated >= filter, or None when the
// mode means "no date filter / since the beginning of time".
//   - all     → None
//   - days N  → today minus N
//   - latest  → lastSyncAt's calendar day (one day earlier for safety),
//               or 30-day fallback when no prior sync exists
pub fn date_threshold(
    mode: SyncMode,
    days: Option<i64>,
    last_sync_at: Option<&str>,
) -> Option<String> {
    match mode {
        SyncMode::All => None,
        SyncMode::Days => Some(date_string_days_ago(days.filter(|d| *d > 0).unwrap_or(30))),
        SyncMode::Latest => {
            if let Some(t) = last_sync_at.and_then(|s| DateTime::parse_from_rfc3339(s).ok()) {
                let local = t.with_timezone(&Local).date_naive() - chrono::Duration::days(1);
                return Some(local.format("%Y-%m-%d").to_string());
            }
            Some(date_string_days_ago(30))
        }
    }
}

pub fn item_id(source: &str, external_id: &str) -> String {
    format!("{source}:{}", super::sha1_hex(external_id))
}

static WS_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").unwrap());

pub fn summarize(value: &str) -> String {
    const MAX: usize = 260;
    let normalized = WS_RE.replace_all(value, " ").trim().to_string();
    if normalized.chars().count() > MAX {
        let head: String = normalized.chars().take(MAX - 3).collect();
        format!("{head}...")
    } else {
        normalized
    }
}

const NAMED_ENTITIES: &[(&str, &str)] = &[
    ("amp", "&"),
    ("lt", "<"),
    ("gt", ">"),
    ("quot", "\""),
    ("apos", "'"),
    ("nbsp", " "),
    ("ndash", "–"),
    ("mdash", "—"),
    ("hellip", "…"),
    ("laquo", "«"),
    ("raquo", "»"),
    ("copy", "©"),
    ("reg", "®"),
    ("trade", "™"),
    ("larr", "←"),
    ("rarr", "→"),
    ("uarr", "↑"),
    ("darr", "↓"),
    ("harr", "↔"),
    ("lArr", "⇐"),
    ("rArr", "⇒"),
    ("uArr", "⇑"),
    ("dArr", "⇓"),
    ("hArr", "⇔"),
    ("bull", "•"),
    ("middot", "·"),
    ("times", "×"),
    ("divide", "÷"),
    ("plusmn", "±"),
    ("minus", "−"),
    ("lsquo", "‘"),
    ("rsquo", "’"),
    ("ldquo", "“"),
    ("rdquo", "”"),
    ("sbquo", "‚"),
    ("bdquo", "„"),
    ("prime", "′"),
    ("Prime", "″"),
    ("deg", "°"),
    ("para", "¶"),
    ("sect", "§"),
    ("not", "¬"),
    ("permil", "‰"),
    ("infin", "∞"),
    ("ne", "≠"),
    ("le", "≤"),
    ("ge", "≥"),
    ("asymp", "≈"),
    ("equiv", "≡"),
];

static ENTITY_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"&(#x?[0-9a-fA-F]+|[a-zA-Z]+);").unwrap());
static STYLE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?is)<style\b[^>]*>.*?</style>").unwrap());
static SCRIPT_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?is)<script\b[^>]*>.*?</script>").unwrap());
static TAG_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]+>").unwrap());

fn named_entity(name: &str) -> Option<&'static str> {
    let find = |n: &str| {
        NAMED_ENTITIES
            .iter()
            .find(|(k, _)| *k == n)
            .map(|(_, v)| *v)
    };
    find(name).or_else(|| find(&name.to_lowercase()))
}

// parseInt semantics: leading digits only, NaN when there are none.
fn parse_leading(digits: &str, radix: u32) -> Option<u32> {
    let end = digits
        .find(|c: char| !c.is_digit(radix))
        .unwrap_or(digits.len());
    u32::from_str_radix(&digits[..end], radix).ok()
}

pub fn decode_entities(value: &str) -> String {
    ENTITY_RE
        .replace_all(value, |caps: &regex::Captures| {
            let whole = caps[0].to_string();
            let entity = &caps[1];
            let code = if let Some(hex) = entity.strip_prefix("#x") {
                parse_leading(hex, 16)
            } else if let Some(dec) = entity.strip_prefix('#') {
                parse_leading(dec, 10)
            } else {
                return named_entity(entity).map(str::to_string).unwrap_or(whole);
            };
            code.and_then(char::from_u32)
                .map(|c| c.to_string())
                .unwrap_or(whole)
        })
        .into_owned()
}

pub fn strip_html(value: &str) -> String {
    let without_style = STYLE_RE.replace_all(value, " ");
    let without_blocks = SCRIPT_RE.replace_all(&without_style, " ");
    TAG_RE.replace_all(&without_blocks, " ").into_owned()
}

pub fn html_to_plain(value: &str) -> String {
    decode_entities(&strip_html(value))
}

fn require_connection<'c>(
    context: &'c ConnectorContext,
) -> Result<(&'c IntegrationConnection, &'c str), String> {
    let connection = context
        .connection
        .as_ref()
        .ok_or("connection is not configured")?;
    let token = context
        .token
        .as_deref()
        .ok_or("access token is not configured")?;
    Ok((connection, token))
}

fn authorization(connection: &IntegrationConnection, token: &str) -> String {
    let account = connection
        .account_hint
        .as_deref()
        .map(str::trim)
        .unwrap_or("");
    if !account.is_empty() && account.contains('@') && connection.cloud_id.is_none() {
        let raw = format!("{account}:{token}");
        format!(
            "Basic {}",
            base64::engine::general_purpose::STANDARD.encode(raw)
        )
    } else {
        format!("Bearer {token}")
    }
}

const FETCH_TIMEOUT_MS: u64 = 30_000;

static HTTP: LazyLock<reqwest::Client> = LazyLock::new(|| {
    reqwest::Client::builder()
        .timeout(Duration::from_millis(FETCH_TIMEOUT_MS))
        .build()
        .unwrap_or_default()
});

async fn fetch_json(
    url: &str,
    connection: &IntegrationConnection,
    token: &str,
    post_json: Option<Value>,
) -> Result<Value, String> {
    let request = match post_json {
        Some(body) => HTTP
            .post(url)
            .header("content-type", "application/json")
            .body(body.to_string()),
        None => HTTP.get(url),
    };
    let timeout = |e: &reqwest::Error| e.is_timeout();
    let response = request
        .header("Accept", "application/json")
        .header("Authorization", authorization(connection, token))
        .send()
        .await
        .map_err(|e| {
            if timeout(&e) {
                format!("request timed out after {FETCH_TIMEOUT_MS}ms: {url}")
            } else {
                e.to_string()
            }
        })?;
    let status = response.status();
    if !status.is_success() {
        let body = response.text().await.unwrap_or_default();
        let snippet: String = body.chars().take(500).collect();
        return Err(format!(
            "request failed: {} {}{}",
            status.as_u16(),
            status.canonical_reason().unwrap_or(""),
            if snippet.is_empty() {
                String::new()
            } else {
                format!(" - {snippet}")
            }
        ));
    }
    response.json::<Value>().await.map_err(|e| {
        if timeout(&e) {
            format!("request timed out after {FETCH_TIMEOUT_MS}ms: {url}")
        } else {
            e.to_string()
        }
    })
}

fn trim_slash(s: &str) -> &str {
    s.strip_suffix('/').unwrap_or(s)
}

pub fn atlassian_api_base(
    connection: &IntegrationConnection,
    product: &str,
) -> Result<String, String> {
    if let Some(cloud_id) = &connection.cloud_id {
        return Ok(format!("https://api.atlassian.com/ex/{product}/{cloud_id}"));
    }
    let base_url = connection
        .base_url
        .as_deref()
        .ok_or("base URL or cloud ID is required")?;
    let base = trim_slash(base_url);
    // Atlassian Cloud serves Confluence under /wiki on the site host; Jira sits at the root.
    if product == "confluence" && !base.ends_with("/wiki") {
        return Ok(format!("{base}/wiki"));
    }
    Ok(base.to_string())
}

fn confluence_web_base(connection: &IntegrationConnection) -> Option<String> {
    let raw = trim_slash(connection.base_url.as_deref()?);
    Some(if raw.ends_with("/wiki") {
        raw.to_string()
    } else {
        format!("{raw}/wiki")
    })
}

fn str_at<'v>(v: &'v Value, path: &[&str]) -> Option<&'v str> {
    path.iter().try_fold(v, |cur, k| cur.get(k))?.as_str()
}

pub fn jira_issue_to_work_item(issue: &Value, connection: &IntegrationConnection) -> WorkItem {
    let key = issue.get("key").and_then(Value::as_str).unwrap_or("");
    let title = str_at(issue, &["fields", "summary"]).unwrap_or(key);
    let description = issue
        .get("fields")
        .and_then(|f| f.get("description"))
        .filter(|d| !d.is_null())
        .cloned()
        .unwrap_or_else(|| json!({}));
    let status = str_at(issue, &["fields", "status", "name"]).unwrap_or("Issue");
    let url = match connection.base_url.as_deref() {
        Some(base) if !base.is_empty() => Some(format!("{}/browse/{key}", trim_slash(base))),
        _ => issue
            .get("self")
            .and_then(Value::as_str)
            .map(str::to_string),
    };
    let author = str_at(issue, &["fields", "assignee", "emailAddress"])
        .or_else(|| str_at(issue, &["fields", "assignee", "displayName"]))
        .map(str::to_string);
    WorkItem {
        id: item_id("jira", key),
        source: "jira".to_string(),
        item_type: "issue".to_string(),
        title: format!("{key} {title}"),
        summary: summarize(&format!("{status} / {title}")),
        content: description.to_string(),
        url,
        author,
        external_id: key.to_string(),
        updated_at: str_at(issue, &["fields", "updated"]).map(str::to_string),
        created_at: str_at(issue, &["fields", "created"])
            .map(str::to_string)
            .unwrap_or_else(now_iso),
        metadata: issue.clone(),
    }
}

fn with_query(base: &str, pairs: &[(&str, &str)]) -> Result<String, String> {
    let mut url = reqwest::Url::parse(base).map_err(|e| format!("Invalid URL: {e}"))?;
    {
        let mut q = url.query_pairs_mut();
        for (k, v) in pairs {
            q.append_pair(k, v);
        }
    }
    Ok(url.to_string())
}

pub fn encode_uri_component(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

pub fn decode_uri_component(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = bytes
            .get(i + 1..i + 3)
            .and_then(|h| std::str::from_utf8(h).ok())
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        match (bytes[i], hex) {
            (b'%', Some(v)) => {
                out.push(v);
                i += 3;
            }
            (b, _) => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

async fn fetch_jira_search_page(
    base: &str,
    connection: &IntegrationConnection,
    token: &str,
    jql: &str,
    next_page_token: Option<&str>,
) -> Result<Value, String> {
    let mut pairs = vec![
        ("jql", jql),
        ("maxResults", "100"),
        ("fields", "*all"),
        ("expand", "names"),
    ];
    if let Some(t) = next_page_token {
        pairs.push(("nextPageToken", t));
    }
    let url = with_query(&format!("{base}/rest/api/3/search/jql"), &pairs)?;
    fetch_json(&url, connection, token, None).await
}

async fn fetch_jira_approximate_count(
    base: &str,
    connection: &IntegrationConnection,
    token: &str,
    jql: &str,
) -> Option<i64> {
    let url = format!("{base}/rest/api/3/search/approximate-count");
    let response = fetch_json(&url, connection, token, Some(json!({ "jql": jql })))
        .await
        .ok()?;
    response
        .get("count")
        .and_then(Value::as_f64)
        .map(|n| n as i64)
}

async fn fetch_jira_legacy_search(
    base: &str,
    connection: &IntegrationConnection,
    token: &str,
    encoded_jql: &str,
) -> Result<Vec<Value>, String> {
    let mut issues: Vec<Value> = Vec::new();
    let mut start_at: u64 = 0;
    loop {
        let url = format!(
            "{base}/rest/api/2/search?jql={encoded_jql}&startAt={start_at}&maxResults=100&fields=*all&expand=names"
        );
        let page = fetch_json(&url, connection, token, None).await?;
        let page_issues = page
            .get("issues")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let page_len = page_issues.len() as u64;
        issues.extend(page_issues);
        let total = page
            .get("total")
            .and_then(Value::as_u64)
            .unwrap_or(issues.len() as u64);
        let returned = page
            .get("maxResults")
            .and_then(Value::as_u64)
            .unwrap_or(page_len);
        if page_len == 0 || issues.len() as u64 >= total {
            break;
        }
        start_at += if returned > 0 { returned } else { page_len };
    }
    Ok(issues)
}

fn quoted_keys(keys: &[String]) -> String {
    keys.iter()
        .map(|k| format!("\"{}\"", k.replace('"', "")))
        .collect::<Vec<_>>()
        .join(",")
}

pub fn build_jira_jql(
    mode: SyncMode,
    days: Option<i64>,
    last_sync_at: Option<&str>,
    selected_project_keys: &[String],
) -> (String, String) {
    let updated = match date_threshold(mode, days, last_sync_at) {
        None => "updated >= \"1970-01-01\"".to_string(),
        Some(t) => format!("updated >= \"{t}\""),
    };
    let project_clause = if selected_project_keys.is_empty() {
        String::new()
    } else {
        format!(" AND project in ({})", quoted_keys(selected_project_keys))
    };
    let filter = format!("{updated}{project_clause}");
    let search = format!("{filter} order by updated desc");
    (filter, search)
}

fn jira_progress_message(fetched: usize, total: Option<i64>) -> String {
    match total {
        Some(t) if t != 0 => format!("{} / {t} JIRA issues", (fetched as i64).min(t)),
        _ => format!("{fetched} JIRA issues fetched"),
    }
}

async fn sync_jira(context: &ConnectorContext<'_>) -> Result<ConnectorOutput, String> {
    let (connection, token) = require_connection(context)?;
    let base = atlassian_api_base(connection, "jira")?;
    let (filter_jql, search_jql) = build_jira_jql(
        context.mode,
        context.days,
        context.last_sync_at.as_deref(),
        &connection.selected_space_keys,
    );
    let encoded_jql = encode_uri_component(&search_jql);
    let mut issues: Vec<Value> = Vec::new();
    let total = fetch_jira_approximate_count(&base, connection, token, &filter_jql).await;
    let first = match total {
        Some(t) if t != 0 => format!("0 / {t} JIRA issues"),
        _ => "Counting JIRA issues".to_string(),
    };
    context.progress(0, total, &first)?;

    let enhanced: Result<(), String> = async {
        let mut next_page_token: Option<String> = None;
        loop {
            let page = fetch_jira_search_page(
                &base,
                connection,
                token,
                &search_jql,
                next_page_token.as_deref(),
            )
            .await?;
            if let Some(page_issues) = page.get("issues").and_then(Value::as_array) {
                issues.extend(page_issues.iter().cloned());
            }
            context.progress(
                issues.len() as i64,
                total,
                &jira_progress_message(issues.len(), total),
            )?;
            next_page_token = page
                .get("nextPageToken")
                .and_then(Value::as_str)
                .map(str::to_string);
            if next_page_token.is_none() || page.get("isLast") == Some(&Value::Bool(true)) {
                break;
            }
        }
        Ok(())
    }
    .await;

    if let Err(enhanced_error) = enhanced {
        if !enhanced_error.contains("404") {
            return Err(enhanced_error);
        }
        match fetch_jira_legacy_search(&base, connection, token, &encoded_jql).await {
            Ok(legacy) => {
                issues.extend(legacy);
                context.progress(
                    issues.len() as i64,
                    total,
                    &jira_progress_message(issues.len(), total),
                )?;
            }
            Err(legacy_error) if legacy_error.contains("410") => return Err(enhanced_error),
            Err(legacy_error) => return Err(legacy_error),
        }
    }

    let items: Vec<WorkItem> = issues
        .iter()
        .map(|issue| jira_issue_to_work_item(issue, connection))
        .collect();
    let message = format!("Imported {} JIRA issues.", items.len());
    Ok(ConnectorOutput {
        items,
        cursor: None,
        message: Some(message),
    })
}

pub fn build_confluence_cql(
    mode: SyncMode,
    days: Option<i64>,
    last_sync_at: Option<&str>,
    selected_space_keys: &[String],
) -> String {
    let base = match date_threshold(mode, days, last_sync_at) {
        None => "type=page".to_string(),
        Some(t) => format!("type=page AND lastmodified >= \"{t}\""),
    };
    if selected_space_keys.is_empty() {
        return format!("{base} order by lastmodified desc");
    }
    format!(
        "{base} AND space in ({}) order by lastmodified desc",
        quoted_keys(selected_space_keys)
    )
}

fn base_of(links: Option<&Value>) -> Option<String> {
    links
        .and_then(|l| l.get("base"))
        .and_then(Value::as_str)
        .map(|b| trim_slash(b).to_string())
}

fn confluence_page_item(page: &Value, web_base: Option<&str>) -> WorkItem {
    let id = match page.get("id") {
        Some(Value::String(s)) => s.clone(),
        Some(v) => v.to_string(),
        None => String::new(),
    };
    // `body.view` is server-rendered HTML, so user mentions resolve to the
    // displayed name (e.g. @김명섭); `body.storage` only carries the account-id.
    let content = str_at(page, &["body", "view", "value"])
        .or_else(|| str_at(page, &["body", "storage", "value"]))
        .unwrap_or("")
        .to_string();
    let webui = str_at(page, &["_links", "webui"]);
    let url = match (webui, web_base) {
        (Some(w), Some(b)) if !w.is_empty() && !b.is_empty() => Some(format!("{b}{w}")),
        _ => None,
    };
    WorkItem {
        id: item_id("confluence", &id),
        source: "confluence".to_string(),
        item_type: "page".to_string(),
        title: decode_entities(page.get("title").and_then(Value::as_str).unwrap_or(&id)),
        summary: summarize(&html_to_plain(&content)),
        content,
        url,
        author: str_at(page, &["version", "by", "email"])
            .or_else(|| str_at(page, &["version", "by", "displayName"]))
            .map(str::to_string),
        external_id: id,
        updated_at: str_at(page, &["version", "when"]).map(str::to_string),
        created_at: now_iso(),
        metadata: page.clone(),
    }
}

async fn sync_confluence(context: &ConnectorContext<'_>) -> Result<ConnectorOutput, String> {
    let (connection, token) = require_connection(context)?;
    let base = atlassian_api_base(connection, "confluence")?;
    let raw_cql = build_confluence_cql(
        context.mode,
        context.days,
        context.last_sync_at.as_deref(),
        &connection.selected_space_keys,
    );
    let cql = encode_uri_component(&raw_cql);
    let limit = 100;
    let safety_cap = if context.mode == SyncMode::All {
        10_000
    } else {
        3000
    };

    println!(
        "[confluence] sync start mode={} cql={raw_cql} requestedLimit={limit} safetyCap={safety_cap}",
        context.mode.as_str()
    );

    let mut items: Vec<WorkItem> = Vec::new();
    let mut seen_ids: HashSet<String> = HashSet::new();
    let mut hit_cap = false;
    let mut page_idx = 0;
    // Confluence Cloud's CQL search returns a cursor in `_links.next` that must
    // be followed; manual `start` offsets are silently ignored and return the
    // same batch repeatedly. Start with our own URL, then follow `next`.
    let mut next_url: Option<String> = Some(format!(
        "{base}/rest/api/content/search?cql={cql}&limit={limit}&expand=body.storage,body.view,version,space"
    ));

    while items.len() < safety_cap {
        let Some(url) = next_url.take() else { break };
        let data = fetch_json(&url, connection, token, None).await?;
        let results = data
            .get("results")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let field = |k: &str| {
            data.get(k)
                .map(|v| v.to_string())
                .unwrap_or_else(|| "?".to_string())
        };
        let links = data.get("_links");
        let id_of = |v: Option<&Value>| {
            v.and_then(|p| p.get("id"))
                .map(|id| {
                    id.as_str()
                        .map(str::to_string)
                        .unwrap_or_else(|| id.to_string())
                })
                .unwrap_or_else(|| "null".to_string())
        };
        println!(
            "[confluence] page#{page_idx} resp(results={}, size={}, limit={}, start={}, totalSize={}, next={}, firstId={}, lastId={})",
            results.len(),
            field("size"),
            field("limit"),
            field("start"),
            field("totalSize"),
            if links.and_then(|l| l.get("next")).is_some() { "present" } else { "absent" },
            id_of(results.first()),
            id_of(results.last()),
        );
        if results.is_empty() {
            println!("[confluence] stop: empty page on page#{page_idx}");
            break;
        }

        let response_base = base_of(links);
        let fallback_base = confluence_web_base(connection);

        let mut page_items: Vec<WorkItem> = Vec::new();
        let mut dup_count = 0;
        for page in &results {
            let id = id_of(Some(page));
            if !seen_ids.insert(id) {
                dup_count += 1;
                continue;
            }
            let web_base = base_of(page.get("_links"))
                .or_else(|| response_base.clone())
                .or_else(|| fallback_base.clone());
            page_items.push(confluence_page_item(page, web_base.as_deref()));
        }

        println!(
            "[confluence] page#{page_idx} new={} dup={dup_count} totalSoFar={}",
            page_items.len(),
            items.len() + page_items.len()
        );

        // Safety net: if Confluence ever returns an all-duplicate page despite
        // following its own `next` cursor, stop instead of looping forever.
        if page_items.is_empty() {
            println!("[confluence] stop: all-duplicates page on page#{page_idx}");
            break;
        }

        items.extend(page_items);
        context.progress(
            items.len() as i64,
            None,
            &format!("{} Confluence pages fetched", items.len()),
        )?;

        match links.and_then(|l| l.get("next")).and_then(Value::as_str) {
            Some(next) => {
                let lower = next.to_ascii_lowercase();
                next_url = Some(
                    if lower.starts_with("http://") || lower.starts_with("https://") {
                        next.to_string()
                    } else if next.starts_with('/') {
                        let root = response_base.clone().unwrap_or_else(|| {
                            base.strip_suffix("/wiki").unwrap_or(&base).to_string()
                        });
                        format!("{root}{next}")
                    } else {
                        format!(
                            "{}/{next}",
                            response_base.clone().unwrap_or_else(|| base.clone())
                        )
                    },
                );
            }
            None => {
                println!("[confluence] stop: no _links.next on page#{page_idx}");
            }
        }
        page_idx += 1;
        if items.len() >= safety_cap {
            hit_cap = true;
            println!("[confluence] stop: safetyCap={safety_cap} reached");
            break;
        }
    }

    println!(
        "[confluence] sync done mode={} totalItems={} hitCap={hit_cap}",
        context.mode.as_str(),
        items.len()
    );

    let message = if hit_cap {
        format!(
            "Imported {} Confluence pages (hit cap of {safety_cap}; rerun to fetch more).",
            items.len()
        )
    } else {
        format!("Imported {} Confluence pages.", items.len())
    };
    Ok(ConnectorOutput {
        items,
        cursor: None,
        message: Some(message),
    })
}

const ONEDRIVE_MAX_FILES: usize = 5000;
const ONEDRIVE_SKIP_NAMES: [&str; 3] = [".DS_Store", "Thumbs.db", "desktop.ini"];

fn extension_of(name: &str) -> String {
    match name.rfind('.') {
        Some(idx) if idx > 0 => name[idx..].to_lowercase(),
        _ => String::new(),
    }
}

pub fn parse_onedrive_folders(base_url: Option<&str>) -> Vec<String> {
    let mut seen = HashSet::new();
    base_url
        .unwrap_or("")
        .split('\n')
        .map(str::trim)
        .filter(|s| !s.is_empty() && seen.insert(s.to_string()))
        .map(str::to_string)
        .collect()
}

fn iso_from(t: SystemTime) -> String {
    DateTime::<Utc>::from(t)
        .format("%Y-%m-%dT%H:%M:%S%.3fZ")
        .to_string()
}

fn with_thousands(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

struct OneDriveWalk<'a, 'c> {
    context: &'a ConnectorContext<'c>,
    items: Vec<WorkItem>,
    seen_paths: HashSet<String>,
    scanned: usize,
    hit_cap: bool,
}

impl OneDriveWalk<'_, '_> {
    fn walk(&mut self, root: &Path, dir: &Path) -> Result<(), String> {
        if self.hit_cap {
            return Ok(());
        }
        let Ok(entries) = std::fs::read_dir(dir) else {
            return Ok(());
        };
        for entry in entries.flatten() {
            if self.hit_cap {
                return Ok(());
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') || ONEDRIVE_SKIP_NAMES.contains(&name.as_str()) {
                continue;
            }
            let full = dir.join(&name);
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            if file_type.is_dir() {
                self.walk(root, &full)?;
                continue;
            }
            if !file_type.is_file() {
                continue;
            }
            let full_str = full.to_string_lossy().into_owned();
            if !self.seen_paths.insert(full_str.clone()) {
                continue;
            }
            let Ok(stat) = std::fs::metadata(&full) else {
                continue;
            };
            self.push_file(root, &full, &full_str, &name, &stat);
            self.scanned += 1;
            if self.scanned % 100 == 0 {
                self.context.progress(
                    self.scanned as i64,
                    None,
                    &format!("{} OneDrive files scanned", self.scanned),
                )?;
            }
            if self.scanned >= ONEDRIVE_MAX_FILES {
                self.hit_cap = true;
                return Ok(());
            }
        }
        Ok(())
    }

    fn push_file(
        &mut self,
        root: &Path,
        full: &Path,
        full_str: &str,
        name: &str,
        stat: &std::fs::Metadata,
    ) {
        let rel = full
            .strip_prefix(root)
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|_| full_str.to_string());
        let modified = stat.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        let created = stat.created().unwrap_or(modified);
        let file_url = reqwest::Url::from_file_path(full)
            .map(|u| u.to_string())
            .unwrap_or_else(|_| format!("file://{full_str}"));
        let external_id = super::sha1_hex(full_str);
        let rel_display = rel.split('/').collect::<Vec<_>>().join(" · ");
        let summary_source = format!("{rel_display} · {} bytes", with_thousands(stat.len()));
        self.items.push(WorkItem {
            id: item_id("onedrive", &external_id),
            source: "onedrive".to_string(),
            item_type: "file".to_string(),
            title: name.to_string(),
            summary: summarize(&summary_source),
            content: rel_display,
            url: Some(file_url),
            author: None,
            external_id,
            updated_at: Some(iso_from(modified)),
            created_at: iso_from(created),
            metadata: json!({
                "absolutePath": full_str,
                "relativePath": rel,
                "size": stat.len(),
                "extension": extension_of(name),
                "rootFolder": root.to_string_lossy(),
            }),
        });
    }
}

async fn sync_onedrive(context: &ConnectorContext<'_>) -> Result<ConnectorOutput, String> {
    let connection = context
        .connection
        .as_ref()
        .ok_or("OneDrive connection is not configured")?;
    let roots = parse_onedrive_folders(connection.base_url.as_deref());
    if roots.is_empty() {
        return Err("OneDrive folder is not configured — pick a folder first".to_string());
    }
    for root in &roots {
        match std::fs::metadata(root) {
            Ok(stat) if stat.is_dir() => {}
            Ok(_) => {
                return Err(format!(
                    "OneDrive folder not accessible: OneDrive path is not a directory: {root}"
                ))
            }
            Err(e) => return Err(format!("OneDrive folder not accessible: {e}")),
        }
    }

    let mut walk = OneDriveWalk {
        context,
        items: Vec::new(),
        seen_paths: HashSet::new(),
        scanned: 0,
        hit_cap: false,
    };
    for root in &roots {
        if walk.hit_cap {
            break;
        }
        let root = Path::new(root);
        walk.walk(root, root)?;
    }

    let folder_summary = if roots.len() == 1 {
        "1 folder".to_string()
    } else {
        format!("{} folders", roots.len())
    };
    let message = if walk.hit_cap {
        format!(
            "Imported {} OneDrive files from {folder_summary} (hit cap of {ONEDRIVE_MAX_FILES}).",
            walk.scanned
        )
    } else {
        format!(
            "Imported {} OneDrive files from {folder_summary}.",
            walk.scanned
        )
    };
    Ok(ConnectorOutput {
        items: walk.items,
        cursor: None,
        message: Some(message),
    })
}

pub async fn fetch_jira_projects(
    connection: &IntegrationConnection,
    token: &str,
) -> Result<Vec<JiraProject>, String> {
    let base = atlassian_api_base(connection, "jira")?;
    let mut all = Vec::new();
    let max_results = 50;
    let mut start_at = 0;
    for _ in 0..200 {
        let url =
            format!("{base}/rest/api/3/project/search?startAt={start_at}&maxResults={max_results}");
        let data = fetch_json(&url, connection, token, None).await?;
        let values = data
            .get("values")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        for project in &values {
            let s = |k: &str| {
                project
                    .get(k)
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string()
            };
            all.push(JiraProject {
                id: s("id"),
                key: s("key"),
                name: s("name"),
            });
        }
        if data.get("isLast") == Some(&Value::Bool(true))
            || values.is_empty()
            || values.len() < max_results
        {
            break;
        }
        start_at += values.len();
    }
    Ok(all)
}

static CURSOR_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[?&]cursor=([^&]+)").unwrap());

pub async fn fetch_confluence_spaces(
    connection: &IntegrationConnection,
    token: &str,
) -> Result<Vec<ConfluenceSpace>, String> {
    let base = atlassian_api_base(connection, "confluence")?;
    let mut all = Vec::new();
    let mut cursor: Option<String> = None;
    for _ in 0..50 {
        let mut pairs = vec![("limit", "250")];
        if let Some(c) = cursor.as_deref() {
            pairs.push(("cursor", c));
        }
        let url = with_query(&format!("{base}/api/v2/spaces"), &pairs)?;
        let data = fetch_json(&url, connection, token, None).await?;
        for space in data
            .get("results")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let s = |k: &str| {
                space
                    .get(k)
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string()
            };
            all.push(ConfluenceSpace {
                id: s("id"),
                key: s("key"),
                name: s("name"),
                space_type: if s("type") == "personal" {
                    "personal"
                } else {
                    "global"
                },
                status: if s("status") == "archived" {
                    "archived"
                } else {
                    "current"
                },
            });
        }
        let Some(next) = str_at(&data, &["_links", "next"]).filter(|n| !n.is_empty()) else {
            break;
        };
        let Some(m) = CURSOR_RE.captures(next) else {
            break;
        };
        cursor = Some(decode_uri_component(&m[1]));
    }
    Ok(all)
}

pub async fn run_connector(
    source: WorkSource,
    context: &ConnectorContext<'_>,
) -> Result<ConnectorOutput, String> {
    match source {
        WorkSource::Jira => sync_jira(context).await,
        WorkSource::Confluence => sync_confluence(context).await,
        WorkSource::Onedrive => sync_onedrive(context).await,
    }
}

pub fn needs_config_result(source: WorkSource, message: &str) -> WorkSyncResult {
    WorkSyncResult {
        source: source.as_str().to_string(),
        imported: 0,
        relations: 0,
        status: "needs_config".to_string(),
        message: Some(message.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::work::test_util::temp_dir;

    fn conn(
        base_url: Option<&str>,
        cloud_id: Option<&str>,
        account: Option<&str>,
    ) -> IntegrationConnection {
        IntegrationConnection {
            id: "c".into(),
            source: "jira".into(),
            label: "J".into(),
            base_url: base_url.map(str::to_string),
            cloud_id: cloud_id.map(str::to_string),
            tenant_id: None,
            client_id: None,
            account_hint: account.map(str::to_string),
            has_secret: true,
            has_oauth: false,
            selected_space_keys: vec![],
            created_at: String::new(),
            updated_at: String::new(),
        }
    }

    #[test]
    fn work_decode_entities_and_html() {
        assert_eq!(
            decode_entities("a &amp; b &LT; &#65;&#x42; &bogus; &#12ab;"),
            "a & b < AB &bogus; \u{c}"
        );
        assert_eq!(decode_entities("&#x110000;"), "&#x110000;");
        assert_eq!(
            html_to_plain("<SCRIPT>x</script><p>a&nbsp;b</p><style a>y\n</style>"),
            "  a b  "
        );
    }

    #[test]
    fn work_summarize_truncates() {
        assert_eq!(summarize("  a \n\t b  "), "a b");
        let long = "가".repeat(300);
        let s = summarize(&long);
        assert_eq!(s.chars().count(), 260);
        assert!(s.ends_with("..."));
    }

    #[test]
    fn work_date_threshold_modes() {
        assert_eq!(date_threshold(SyncMode::All, None, None), None);
        let today = Local::now().date_naive();
        let d = |n| {
            (today - chrono::Duration::days(n))
                .format("%Y-%m-%d")
                .to_string()
        };
        assert_eq!(date_threshold(SyncMode::Days, Some(7), None), Some(d(7)));
        assert_eq!(date_threshold(SyncMode::Days, Some(0), None), Some(d(30)));
        assert_eq!(
            date_threshold(SyncMode::Latest, None, Some("garbage")),
            Some(d(30))
        );
        let last = Local::now().to_rfc3339();
        assert_eq!(
            date_threshold(SyncMode::Latest, None, Some(&last)),
            Some(d(1))
        );
    }

    #[test]
    fn work_jql_and_cql() {
        let (filter, search) =
            build_jira_jql(SyncMode::All, None, None, &["A\"B".into(), "C".into()]);
        assert_eq!(
            filter,
            "updated >= \"1970-01-01\" AND project in (\"AB\",\"C\")"
        );
        assert_eq!(search, format!("{filter} order by updated desc"));
        assert_eq!(
            build_confluence_cql(SyncMode::All, None, None, &[]),
            "type=page order by lastmodified desc"
        );
        let cql = build_confluence_cql(SyncMode::Days, Some(3), None, &["S".into()]);
        assert!(cql.starts_with("type=page AND lastmodified >= \""));
        assert!(cql.ends_with(" AND space in (\"S\") order by lastmodified desc"));
    }

    #[test]
    fn work_api_base_and_auth() {
        let c = conn(Some("https://x.atlassian.net/"), None, Some(" me@x.com "));
        assert_eq!(
            atlassian_api_base(&c, "jira").unwrap(),
            "https://x.atlassian.net"
        );
        assert_eq!(
            atlassian_api_base(&c, "confluence").unwrap(),
            "https://x.atlassian.net/wiki"
        );
        assert_eq!(
            confluence_web_base(&c).as_deref(),
            Some("https://x.atlassian.net/wiki")
        );
        assert!(authorization(&c, "t").starts_with("Basic "));
        let cloud = conn(None, Some("cid"), Some("me@x.com"));
        assert_eq!(
            atlassian_api_base(&cloud, "jira").unwrap(),
            "https://api.atlassian.com/ex/jira/cid"
        );
        assert_eq!(authorization(&cloud, "t"), "Bearer t");
        assert!(atlassian_api_base(&conn(None, None, None), "jira").is_err());
    }

    #[test]
    fn work_uri_component_roundtrip() {
        assert_eq!(encode_uri_component("a b\"가(x)"), "a%20b%22%EA%B0%80(x)");
        assert_eq!(decode_uri_component("a%20b%EA%B0%80%zz"), "a b가%zz");
    }

    #[test]
    fn work_jira_issue_mapping() {
        let issue = json!({
            "id": "1", "key": "ABC-1", "self": "https://api/1",
            "fields": {"summary": "Login", "status": {"name": "Open"},
                       "assignee": {"displayName": "Kim"}, "updated": "u", "created": "c"}
        });
        let it = jira_issue_to_work_item(&issue, &conn(Some("https://x/"), None, None));
        assert_eq!(it.title, "ABC-1 Login");
        assert_eq!(it.summary, "Open / Login");
        assert_eq!(it.content, "{}");
        assert_eq!(it.url.as_deref(), Some("https://x/browse/ABC-1"));
        assert_eq!(it.author.as_deref(), Some("Kim"));
        assert_eq!(it.id, item_id("jira", "ABC-1"));
        let it = jira_issue_to_work_item(&issue, &conn(None, Some("c"), None));
        assert_eq!(it.url.as_deref(), Some("https://api/1"));
    }

    #[test]
    fn work_confluence_page_mapping() {
        let page = json!({"id": "9", "title": "A &amp; B", "_links": {"webui": "/spaces/X/9"},
            "body": {"view": {"value": "<p>hello</p>"}}, "version": {"when": "w", "by": {"displayName": "Lee"}}});
        let it = confluence_page_item(&page, Some("https://x/wiki"));
        assert_eq!(it.title, "A & B");
        assert_eq!(it.summary, "hello");
        assert_eq!(it.url.as_deref(), Some("https://x/wiki/spaces/X/9"));
        assert_eq!(it.author.as_deref(), Some("Lee"));
    }

    #[test]
    fn work_onedrive_folders_and_walk() {
        assert_eq!(
            parse_onedrive_folders(Some(" /a \n\n/b\n/a")),
            vec!["/a", "/b"]
        );
        assert!(parse_onedrive_folders(None).is_empty());
        assert_eq!(extension_of(".bashrc"), "");
        assert_eq!(extension_of("A.PDF"), ".pdf");
        assert_eq!(with_thousands(1234567), "1,234,567");
        assert_eq!(with_thousands(12), "12");

        let root = temp_dir();
        std::fs::create_dir_all(root.join("sub")).unwrap();
        std::fs::write(root.join("sub/report.DOCX"), b"hello").unwrap();
        std::fs::write(root.join(".hidden"), b"x").unwrap();
        std::fs::write(root.join("Thumbs.db"), b"x").unwrap();
        let mut c = conn(Some(root.to_str().unwrap()), None, None);
        c.source = "onedrive".into();
        let ctx = ConnectorContext {
            connection: Some(c),
            token: None,
            last_sync_at: None,
            mode: SyncMode::Latest,
            days: None,
            on_progress: None,
        };
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let out = rt
            .block_on(run_connector(WorkSource::Onedrive, &ctx))
            .unwrap();
        assert_eq!(out.items.len(), 1);
        let it = &out.items[0];
        assert_eq!(it.title, "report.DOCX");
        assert_eq!(it.content, "sub · report.DOCX");
        assert_eq!(it.summary, "sub · report.DOCX · 5 bytes");
        assert_eq!(it.metadata["extension"], ".docx");
        assert!(it.url.as_deref().unwrap().starts_with("file:///"));
        assert_eq!(
            out.message.as_deref(),
            Some("Imported 1 OneDrive files from 1 folder.")
        );

        let missing = ConnectorContext {
            connection: Some(conn(Some("/definitely/missing/dir"), None, None)),
            ..ctx
        };
        let err = rt
            .block_on(run_connector(WorkSource::Onedrive, &missing))
            .err()
            .unwrap();
        assert!(err.starts_with("OneDrive folder not accessible: "));
    }

    #[test]
    fn work_require_connection_errors() {
        let ctx = ConnectorContext {
            connection: None,
            token: None,
            last_sync_at: None,
            mode: SyncMode::All,
            days: None,
            on_progress: None,
        };
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let err = rt
            .block_on(run_connector(WorkSource::Jira, &ctx))
            .err()
            .unwrap();
        assert_eq!(err, "connection is not configured");
    }
}

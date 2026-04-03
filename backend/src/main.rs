use axum::{
    extract::{Query, State},
    http::{Method, StatusCode},
    response::IntoResponse,
    routing::{get, post},
    Json, Router,
};
use chrono::{NaiveDate, Utc};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::{
    cmp::Ordering,
    fmt,
    net::SocketAddr,
    process::Command,
    sync::Arc,
    thread,
    time::{SystemTime, UNIX_EPOCH},
};
use tokio::sync::Mutex;
use tower_http::cors::{Any, CorsLayer};

const DB_PATH: &str = "scanner.db";
const TRADING_DAYS_52W: usize = 252;

#[derive(Clone)]
struct AppState {
    db: Arc<Mutex<Connection>>,
}

#[derive(Debug, Serialize, Deserialize, Clone, Copy)]
#[serde(rename_all = "snake_case")]
enum Universe {
    Top100,
    Top500,
}

#[derive(Debug, Serialize, Deserialize, Clone, Copy)]
#[serde(rename_all = "snake_case")]
enum Market {
    Us,
    India,
}

impl Universe {
    fn size(self) -> usize {
        match self {
            Universe::Top100 => 100,
            Universe::Top500 => 500,
        }
    }
}

impl fmt::Display for Universe {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Universe::Top100 => write!(f, "top100"),
            Universe::Top500 => write!(f, "top500"),
        }
    }
}

impl fmt::Display for Market {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Market::Us => write!(f, "us"),
            Market::India => write!(f, "india"),
        }
    }
}

#[derive(Debug, Deserialize)]
struct ScanRequest {
    market: Market,
    universe: Universe,
}

#[derive(Debug, Serialize)]
struct ScanResponse {
    market: Market,
    universe: Universe,
    scanned: usize,
    failed: usize,
    new_prices: usize,
    sample_errors: Vec<String>,
}

#[derive(Debug, Serialize)]
struct ApiResultRow {
    ticker: String,
    current_price: f64,
    high_52w: f64,
    low_52w: f64,
    pct_away_high: f64,
    pct_away_low: f64,
    prices: Vec<f64>,
}

#[derive(Debug, Serialize)]
struct ResultsResponse {
    market: String,
    universe: String,
    count: usize,
    results: Vec<ApiResultRow>,
}

#[derive(Debug)]
struct SnapshotRow {
    market: String,
    universe: String,
    row: ApiResultRow,
}

#[derive(Debug, Deserialize)]
struct ResultsQuery {
    market: Option<String>,
    universe: Option<String>,
    max_away_high: Option<f64>,
    max_away_low: Option<f64>,
    min_price: Option<f64>,
    max_price: Option<f64>,
    ticker: Option<String>,
    limit: Option<usize>,
}

#[derive(Debug, Deserialize)]
struct YahooChartResponse {
    chart: YahooChart,
}

#[derive(Debug, Deserialize)]
struct YahooChart {
    result: Option<Vec<YahooResult>>,
}

#[derive(Debug, Deserialize)]
struct YahooResult {
    timestamp: Option<Vec<i64>>,
    indicators: YahooIndicators,
}

#[derive(Debug, Deserialize)]
struct YahooIndicators {
    quote: Vec<YahooQuote>,
}

#[derive(Debug, Deserialize)]
struct YahooQuote {
    close: Option<Vec<Option<f64>>>,
}

#[derive(Debug, Deserialize)]
struct NseNifty500Row {
    #[serde(rename = "Symbol")]
    symbol: String,
}

#[tokio::main]
async fn main() {
    let conn = Connection::open(DB_PATH).expect("failed to open scanner.db");
    init_db(&conn).expect("failed to initialize schema");

    let state = AppState {
        db: Arc::new(Mutex::new(conn)),
    };

    let cors = CorsLayer::new()
        .allow_origin(Any)
        .allow_methods([Method::GET, Method::POST])
        .allow_headers(Any);

    let app = Router::new()
        .route("/api/health", get(health))
        .route("/api/scan", post(run_scan))
        .route("/api/results", get(get_results))
        .with_state(state)
        .layer(cors);

    let addr: SocketAddr = "127.0.0.1:8080".parse().unwrap();
    println!("Backend listening on http://{addr}");
    let listener = tokio::net::TcpListener::bind(addr).await.unwrap();
    axum::serve(listener, app).await.unwrap();
}

async fn health() -> &'static str {
    "ok"
}

async fn run_scan(
    State(state): State<AppState>,
    Json(payload): Json<ScanRequest>,
) -> Result<impl IntoResponse, (StatusCode, String)> {
    let tickers = build_tickers(payload.market, payload.universe);
    let mut scanned = 0_usize;
    let mut failed = 0_usize;
    let mut new_prices = 0_usize;
    let mut sample_errors: Vec<String> = Vec::new();
    let cookie_file = build_cookie_file_path();
    let _ = prime_yahoo_cookie(&cookie_file);

    for ticker in tickers {
        let latest_date = {
            let db = state.db.lock().await;
            get_latest_trade_date(&db, payload.market, &ticker).map_err(internal_error)?
        };

        let ticker_for_fetch = ticker.clone();
        let cookie_for_fetch = cookie_file.clone();
        match tokio::task::spawn_blocking(move || {
            fetch_incremental_prices(&ticker_for_fetch, latest_date, &cookie_for_fetch)
        })
            .await
            .map_err(internal_error)?
        {
            Ok(rows) => {
                if !rows.is_empty() {
                    let db = state.db.lock().await;
                    new_prices += insert_price_rows(&db, payload.market, &ticker, &rows)
                        .map_err(internal_error)?;
                }
            }
            Err(err) => {
                failed += 1;
                if sample_errors.len() < 5 {
                    sample_errors.push(format!("{ticker}: {err}"));
                }
                continue;
            }
        }

        let prices = {
            let db = state.db.lock().await;
            get_recent_prices(&db, payload.market, &ticker, TRADING_DAYS_52W).map_err(internal_error)?
        };

        if prices.len() < 30 {
            failed += 1;
            continue;
        }

        let (low_52w, high_52w, current_price, pct_away_high, pct_away_low) =
            compute_stats_single_pass(&prices);
        let prices_json = serde_json::to_string(&prices).map_err(internal_error)?;

        let db = state.db.lock().await;
        upsert_scan_snapshot(
            &db,
            payload.market,
            payload.universe,
            &ticker,
            current_price,
            high_52w,
            low_52w,
            pct_away_high,
            pct_away_low,
            &prices_json,
        )
        .map_err(internal_error)?;
        scanned += 1;
    }

    Ok(Json(ScanResponse {
        market: payload.market,
        universe: payload.universe,
        scanned,
        failed,
        new_prices,
        sample_errors,
    }))
}

async fn get_results(
    State(state): State<AppState>,
    Query(query): Query<ResultsQuery>,
) -> Result<impl IntoResponse, (StatusCode, String)> {
    let db = state.db.lock().await;

    let (market, universe) = db
        .query_row(
            r#"
            SELECT market, universe
            FROM scan_snapshots
            ORDER BY updated_at DESC
            LIMIT 1
            "#,
            [],
            |row| {
                let market = row.get::<_, String>(0)?;
                let universe = row.get::<_, String>(1)?;
                Ok((market, universe))
            },
        )
        .unwrap_or_else(|_| ("not_scanned".to_string(), "not_scanned".to_string()));

    let mut stmt = db
        .prepare(
            r#"
            SELECT market, universe, ticker, current_price, high_52w, low_52w, pct_away_high, pct_away_low, prices_json
            FROM scan_snapshots
            ORDER BY ticker ASC
            "#,
        )
        .map_err(internal_error)?;

    let mapped = stmt
        .query_map([], |row| {
            let prices_json: String = row.get(8)?;
            let prices = serde_json::from_str::<Vec<f64>>(&prices_json).unwrap_or_default();
            Ok(SnapshotRow {
                market: row.get(0)?,
                universe: row.get(1)?,
                row: ApiResultRow {
                    ticker: row.get(2)?,
                    current_price: row.get(3)?,
                    high_52w: row.get(4)?,
                    low_52w: row.get(5)?,
                    pct_away_high: row.get(6)?,
                    pct_away_low: row.get(7)?,
                    prices,
                },
            })
        })
        .map_err(internal_error)?;

    let mut snapshots = Vec::new();
    for item in mapped {
        snapshots.push(item.map_err(internal_error)?);
    }

    let filtered_market = query.market.unwrap_or_else(|| market.clone());
    let filtered_universe = query.universe.unwrap_or_else(|| universe.clone());
    let ticker_filter = query.ticker.map(|v| v.to_uppercase());

    snapshots.retain(|snapshot| {
        let row = &snapshot.row;
        let pass_market = snapshot.market == filtered_market;
        let pass_universe = snapshot.universe == filtered_universe;
        let pass_high = query
            .max_away_high
            .map(|v| row.pct_away_high <= v)
            .unwrap_or(true);
        let pass_low = query
            .max_away_low
            .map(|v| row.pct_away_low <= v)
            .unwrap_or(true);
        let pass_min_price = query
            .min_price
            .map(|v| row.current_price >= v)
            .unwrap_or(true);
        let pass_max_price = query
            .max_price
            .map(|v| row.current_price <= v)
            .unwrap_or(true);
        let pass_ticker = ticker_filter
            .as_ref()
            .map(|needle| row.ticker.to_uppercase().contains(needle))
            .unwrap_or(true);

        pass_market
            && pass_universe
            && pass_high
            && pass_low
            && pass_min_price
            && pass_max_price
            && pass_ticker
    });

    let mut results: Vec<ApiResultRow> = snapshots.into_iter().map(|snapshot| snapshot.row).collect();

    if let Some(limit) = query.limit {
        results.truncate(limit);
    }

    results.sort_by(|a, b| {
        a.pct_away_high
            .partial_cmp(&b.pct_away_high)
            .unwrap_or(Ordering::Equal)
    });

    Ok(Json(ResultsResponse {
        market: filtered_market,
        universe: filtered_universe,
        count: results.len(),
        results,
    }))
}

fn compute_stats_single_pass(prices: &[f64]) -> (f64, f64, f64, f64, f64) {
    let mut low_52w = f64::INFINITY;
    let mut high_52w = f64::NEG_INFINITY;

    for &price in prices {
        if price < low_52w {
            low_52w = price;
        }
        if price > high_52w {
            high_52w = price;
        }
    }

    let current_price = *prices.last().unwrap_or(&0.0);
    let pct_away_high = if high_52w > 0.0 {
        ((high_52w - current_price) / high_52w) * 100.0
    } else {
        0.0
    };
    let pct_away_low = if low_52w > 0.0 {
        ((current_price - low_52w) / low_52w) * 100.0
    } else {
        0.0
    };

    (
        round2(low_52w),
        round2(high_52w),
        round2(current_price),
        round2(pct_away_high.max(0.0)),
        round2(pct_away_low.max(0.0)),
    )
}

fn build_tickers(market: Market, universe: Universe) -> Vec<String> {
    let target = universe.size();

    if let Market::India = market {
        if let Ok(mut nse_symbols) = fetch_nse_nifty500_symbols() {
            nse_symbols.truncate(target.min(nse_symbols.len()));
            if !nse_symbols.is_empty() {
                return nse_symbols;
            }
        }
    }

    let base = match market {
        Market::Us => vec![
            "AAPL", "MSFT", "NVDA", "AMZN", "GOOGL", "META", "TSLA", "BRK.B", "LLY", "AVGO",
            "JPM", "V", "UNH", "XOM", "MA", "COST", "PG", "JNJ", "HD", "MRK",
        ],
        Market::India => vec![
            "RELIANCE.NS",
            "TCS.NS",
            "HDFCBANK.NS",
            "ICICIBANK.NS",
            "INFY.NS",
            "SBIN.NS",
            "BHARTIARTL.NS",
            "ITC.NS",
            "LT.NS",
            "KOTAKBANK.NS",
            "AXISBANK.NS",
            "ASIANPAINT.NS",
            "SUNPHARMA.NS",
            "ULTRACEMCO.NS",
            "BAJFINANCE.NS",
            "MARUTI.NS",
            "HCLTECH.NS",
            "NTPC.NS",
            "POWERGRID.NS",
            "TITAN.NS",
        ],
    };

    let mut tickers: Vec<String> = base.into_iter().map(String::from).collect();
    if matches!(market, Market::India) && target > tickers.len() {
        while tickers.len() < target {
            tickers.push(format!("INDIA{:03}.NS", tickers.len() + 1));
        }
    }
    tickers.into_iter().take(target).collect()
}

fn init_db(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS daily_prices (
            market TEXT NOT NULL,
            ticker TEXT NOT NULL,
            trade_date TEXT NOT NULL,
            close REAL NOT NULL,
            PRIMARY KEY (market, ticker, trade_date)
        );

        CREATE TABLE IF NOT EXISTS scan_snapshots (
            market TEXT NOT NULL,
            universe TEXT NOT NULL,
            ticker TEXT NOT NULL,
            current_price REAL NOT NULL,
            high_52w REAL NOT NULL,
            low_52w REAL NOT NULL,
            pct_away_high REAL NOT NULL,
            pct_away_low REAL NOT NULL,
            prices_json TEXT NOT NULL,
            updated_at TEXT NOT NULL,
            PRIMARY KEY (market, universe, ticker)
        );

        CREATE INDEX IF NOT EXISTS idx_daily_prices_market_ticker_date
            ON daily_prices (market, ticker, trade_date);
        CREATE INDEX IF NOT EXISTS idx_scan_snapshots_market_universe
            ON scan_snapshots (market, universe);
        "#,
    )
}

fn get_latest_trade_date(
    conn: &Connection,
    market: Market,
    ticker: &str,
) -> rusqlite::Result<Option<NaiveDate>> {
    let latest: Option<String> = conn.query_row(
        "SELECT MAX(trade_date) FROM daily_prices WHERE market = ?1 AND ticker = ?2",
        params![market.to_string(), ticker],
        |row| row.get(0),
    )?;

    Ok(latest.and_then(|d| NaiveDate::parse_from_str(&d, "%Y-%m-%d").ok()))
}

fn insert_price_rows(
    conn: &Connection,
    market: Market,
    ticker: &str,
    rows: &[(String, f64)],
) -> rusqlite::Result<usize> {
    let tx = conn.unchecked_transaction()?;
    let mut inserted = 0_usize;

    {
        let mut stmt = tx.prepare(
            r#"
            INSERT OR IGNORE INTO daily_prices (market, ticker, trade_date, close)
            VALUES (?1, ?2, ?3, ?4)
            "#,
        )?;

        for (trade_date, close) in rows {
            let count = stmt.execute(params![market.to_string(), ticker, trade_date, close])?;
            inserted += count;
        }
    }

    tx.commit()?;
    Ok(inserted)
}

fn get_recent_prices(
    conn: &Connection,
    market: Market,
    ticker: &str,
    limit: usize,
) -> rusqlite::Result<Vec<f64>> {
    let mut stmt = conn.prepare(
        r#"
        SELECT close
        FROM daily_prices
        WHERE market = ?1 AND ticker = ?2
        ORDER BY trade_date DESC
        LIMIT ?3
        "#,
    )?;

    let rows = stmt.query_map(params![market.to_string(), ticker, limit as i64], |row| {
        row.get::<_, f64>(0)
    })?;

    let mut prices = Vec::new();
    for row in rows {
        prices.push(row?);
    }
    prices.reverse();
    Ok(prices)
}

#[allow(clippy::too_many_arguments)]
fn upsert_scan_snapshot(
    conn: &Connection,
    market: Market,
    universe: Universe,
    ticker: &str,
    current_price: f64,
    high_52w: f64,
    low_52w: f64,
    pct_away_high: f64,
    pct_away_low: f64,
    prices_json: &str,
) -> rusqlite::Result<()> {
    conn.execute(
        r#"
        INSERT INTO scan_snapshots
        (market, universe, ticker, current_price, high_52w, low_52w, pct_away_high, pct_away_low, prices_json, updated_at)
        VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
        ON CONFLICT(market, universe, ticker)
        DO UPDATE SET
            current_price = excluded.current_price,
            high_52w = excluded.high_52w,
            low_52w = excluded.low_52w,
            pct_away_high = excluded.pct_away_high,
            pct_away_low = excluded.pct_away_low,
            prices_json = excluded.prices_json,
            updated_at = excluded.updated_at
        "#,
        params![
            market.to_string(),
            universe.to_string(),
            ticker,
            current_price,
            high_52w,
            low_52w,
            pct_away_high,
            pct_away_low,
            prices_json,
            Utc::now().to_rfc3339()
        ],
    )?;
    Ok(())
}

fn fetch_incremental_prices(
    ticker: &str,
    latest_date: Option<NaiveDate>,
    cookie_file: &str,
) -> Result<Vec<(String, f64)>, String> {
    // Yahoo chart endpoint expects URL-safe symbol values.
    let encoded_ticker = percent_encode_for_url_path(ticker);
    let mut url = format!(
        "https://query1.finance.yahoo.com/v8/finance/chart/{}?interval=1d&events=history&includeAdjustedClose=true",
        encoded_ticker
    );

    if let Some(latest) = latest_date {
        let start_dt = latest
            .and_hms_opt(0, 0, 0)
            .ok_or("invalid latest date")?
            .and_utc()
            .timestamp()
            + 86_400;
        let end_dt = Utc::now().timestamp() + 86_400;

        if start_dt >= end_dt {
            return Ok(Vec::new());
        }

        url.push_str(&format!("&period1={start_dt}&period2={end_dt}"));
    } else {
        url.push_str("&range=1y");
    }

    let mut body = String::new();
    let mut http_code: u16 = 0;
    let max_attempts = 3;
    for attempt in 1..=max_attempts {
        let output = Command::new("curl")
            .arg("-sL")
            .arg("--max-time")
            .arg("20")
            .arg("-A")
            .arg("Mozilla/5.0")
            .arg("-H")
            .arg("Accept: application/json")
            .arg("-b")
            .arg(cookie_file)
            .arg("-c")
            .arg(cookie_file)
            .arg("-w")
            .arg("\nHTTP_STATUS:%{http_code}")
            .arg(&url)
            .output()
            .map_err(|e| format!("curl execution failed for {ticker}: {e}"))?;

        if !output.status.success() {
            return Err(format!(
                "curl returned non-zero status for {ticker}: {}",
                output.status
            ));
        }

        let raw = String::from_utf8(output.stdout)
            .map_err(|e| format!("invalid utf8 response for {ticker}: {e}"))?;
        let (parsed_body, parsed_status) = split_body_and_status(&raw)?;
        body = parsed_body.to_string();
        http_code = parsed_status;

        if http_code != 429 {
            break;
        }
        if attempt < max_attempts {
            let _ = prime_yahoo_cookie(cookie_file);
            thread::sleep(std::time::Duration::from_millis((attempt as u64) * 500));
        }
    }

    if http_code == 429 {
        return Err("rate limited by Yahoo (HTTP 429) after retries".to_string());
    }
    if http_code >= 400 {
        return Err(format!("Yahoo returned HTTP {http_code}"));
    }

    let parsed: YahooChartResponse = serde_json::from_str(&body)
        .map_err(|e| format!("json parse failed for {ticker}: {e}"))?;

    let result = parsed
        .chart
        .result
        .and_then(|mut r| {
            if r.is_empty() {
                None
            } else {
                Some(r.remove(0))
            }
        })
        .ok_or_else(|| format!("no chart result for {ticker}"))?;

    let timestamps = result
        .timestamp
        .ok_or_else(|| format!("no timestamps for {ticker}"))?;

    let closes = result
        .indicators
        .quote
        .first()
        .and_then(|q| q.close.clone())
        .ok_or_else(|| format!("no close data for {ticker}"))?;

    let mut rows = Vec::new();
    for (idx, ts) in timestamps.iter().enumerate() {
        let close = closes.get(idx).and_then(|v| *v);
        if let Some(close) = close {
            if close > 0.0 {
                let date = chrono::DateTime::from_timestamp(*ts, 0)
                    .ok_or_else(|| format!("invalid timestamp for {ticker}"))?
                    .date_naive()
                    .format("%Y-%m-%d")
                    .to_string();
                rows.push((date, round2(close)));
            }
        }
    }

    Ok(rows)
}

fn build_cookie_file_path() -> String {
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    format!("/tmp/yahoo_cookie_{ts}.txt")
}

fn prime_yahoo_cookie(cookie_file: &str) -> Result<(), String> {
    let output = Command::new("curl")
        .arg("-sL")
        .arg("--max-time")
        .arg("20")
        .arg("-A")
        .arg("Mozilla/5.0")
        .arg("-c")
        .arg(cookie_file)
        .arg("https://finance.yahoo.com/quote/AAPL/history")
        .output()
        .map_err(|e| format!("failed to prime Yahoo cookie: {e}"))?;

    if !output.status.success() {
        return Err(format!(
            "failed to prime Yahoo cookie, curl status {}",
            output.status
        ));
    }
    Ok(())
}

fn split_body_and_status(raw: &str) -> Result<(&str, u16), String> {
    let marker = "\nHTTP_STATUS:";
    let Some(pos) = raw.rfind(marker) else {
        return Err("missing HTTP status marker from curl output".to_string());
    };
    let body = &raw[..pos];
    let status_str = raw[(pos + marker.len())..].trim();
    let status = status_str
        .parse::<u16>()
        .map_err(|_| format!("invalid HTTP status marker: {status_str}"))?;
    Ok((body, status))
}

fn fetch_nse_nifty500_symbols() -> Result<Vec<String>, String> {
    let output = Command::new("curl")
        .arg("-sL")
        .arg("--max-time")
        .arg("25")
        .arg("-A")
        .arg("Mozilla/5.0")
        .arg("https://archives.nseindia.com/content/indices/ind_nifty500list.csv")
        .output()
        .map_err(|e| format!("failed to fetch NSE list: {e}"))?;

    if !output.status.success() {
        return Err(format!("NSE list request failed: {}", output.status));
    }

    let csv_text = String::from_utf8(output.stdout)
        .map_err(|e| format!("invalid utf8 from NSE list: {e}"))?;
    if csv_text.trim().is_empty() {
        return Err("NSE list returned empty body".to_string());
    }

    let mut rdr = csv::ReaderBuilder::new()
        .has_headers(true)
        .from_reader(csv_text.as_bytes());

    let mut tickers = Vec::new();
    for row in rdr.deserialize::<NseNifty500Row>() {
        let row = row.map_err(|e| format!("failed to parse NSE CSV row: {e}"))?;
        let symbol = row.symbol.trim();
        if symbol.is_empty() {
            continue;
        }
        tickers.push(format!("{symbol}.NS"));
    }

    if tickers.is_empty() {
        return Err("NSE list parsed but produced zero symbols".to_string());
    }

    Ok(tickers)
}

fn percent_encode_for_url_path(input: &str) -> String {
    let mut encoded = String::with_capacity(input.len());
    for b in input.bytes() {
        let is_unreserved = b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~');
        if is_unreserved {
            encoded.push(b as char);
        } else {
            encoded.push('%');
            encoded.push_str(&format!("{:02X}", b));
        }
    }
    encoded
}

fn round2(value: f64) -> f64 {
    (value * 100.0).round() / 100.0
}

fn internal_error<E: ToString>(err: E) -> (StatusCode, String) {
    (StatusCode::INTERNAL_SERVER_ERROR, err.to_string())
}

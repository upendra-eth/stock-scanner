import { useMemo, useState } from "react";
import StockCardChart from "./components/StockCardChart";

const API_BASE = "http://127.0.0.1:8080";

const universeOptions = [
  { label: "Top 100", value: "top100" },
  { label: "Top 500", value: "top500" },
];

const marketOptions = [
  { label: "US Market", value: "us" },
  { label: "Indian Market", value: "india" },
];

export default function App() {
  const [market, setMarket] = useState("us");
  const [universe, setUniverse] = useState("top100");
  const [maxAwayFromHigh, setMaxAwayFromHigh] = useState(15);
  const [maxAwayFromLow, setMaxAwayFromLow] = useState(60);
  const [tickerSearch, setTickerSearch] = useState("");
  const [minPrice, setMinPrice] = useState(0);
  const [rows, setRows] = useState([]);
  const [isLoading, setIsLoading] = useState(false);
  const [status, setStatus] = useState("Choose filters and run a scan.");

  const filteredRows = useMemo(
    () =>
      rows.filter(
        (row) =>
          row.pct_away_high <= Number(maxAwayFromHigh) &&
          row.pct_away_low <= Number(maxAwayFromLow) &&
          row.current_price >= Number(minPrice || 0) &&
          row.ticker.toUpperCase().includes(tickerSearch.toUpperCase())
      ),
    [rows, maxAwayFromHigh, maxAwayFromLow, minPrice, tickerSearch]
  );

  const runScan = async () => {
    setIsLoading(true);
    setStatus("Running scan...");

    try {
      const scanResp = await fetch(`${API_BASE}/api/scan`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ market, universe }),
      });
      if (!scanResp.ok) throw new Error("Scan request failed");
      const scanData = await scanResp.json();

      const params = new URLSearchParams({
        market,
        universe,
        max_away_high: String(maxAwayFromHigh),
        max_away_low: String(maxAwayFromLow),
        min_price: String(minPrice || 0),
      });
      if (tickerSearch.trim()) params.set("ticker", tickerSearch.trim());

      const resultsResp = await fetch(`${API_BASE}/api/results?${params.toString()}`);
      if (!resultsResp.ok) throw new Error("Results request failed");
      const resultsData = await resultsResp.json();

      setRows(resultsData.results ?? []);
      const baseStatus = `Scanned ${scanData.scanned ?? 0} stocks (${scanData.new_prices ?? 0} new prices, ${
        scanData.failed ?? 0
      } failed) in ${resultsData.market ?? "unknown_market"} / ${
        resultsData.universe ?? "unknown_universe"
      }.`;
      const errorHint =
        Array.isArray(scanData.sample_errors) && scanData.sample_errors.length > 0
          ? ` Example: ${scanData.sample_errors[0]}`
          : "";
      setStatus(`${baseStatus}${errorHint}`);
    } catch (err) {
      setStatus(`Error: ${err.message}`);
    } finally {
      setIsLoading(false);
    }
  };

  return (
    <div className="min-h-screen bg-slate-950 text-slate-100">
      <div className="mx-auto max-w-[1600px] px-4 py-6">
        <header className="mb-6 flex flex-col gap-2 border-b border-slate-800 pb-4 sm:flex-row sm:items-center sm:justify-between">
          <div>
            <h1 className="text-2xl font-bold text-slate-100">
              Local Stock Scanner
            </h1>
            <p className="text-sm text-slate-400">
              52-week highs/lows scan with local Rust + SQLite backend
            </p>
          </div>
          <span className="rounded-md border border-slate-700 bg-slate-900 px-3 py-1 text-xs text-slate-300">
            {status}
          </span>
        </header>

        <section className="mb-6 grid gap-4 rounded-xl border border-slate-800 bg-slate-900/70 p-4 lg:grid-cols-6">
          <label className="flex flex-col gap-2 text-sm">
            <span className="text-slate-300">Market</span>
            <select
              className="rounded-md border border-slate-700 bg-slate-950 px-3 py-2 text-slate-100 outline-none focus:border-cyan-500"
              value={market}
              onChange={(event) => setMarket(event.target.value)}
            >
              {marketOptions.map((option) => (
                <option key={option.value} value={option.value}>
                  {option.label}
                </option>
              ))}
            </select>
          </label>

          <label className="flex flex-col gap-2 text-sm">
            <span className="text-slate-300">Universe</span>
            <select
              className="rounded-md border border-slate-700 bg-slate-950 px-3 py-2 text-slate-100 outline-none focus:border-cyan-500"
              value={universe}
              onChange={(event) => setUniverse(event.target.value)}
            >
              {universeOptions.map((option) => (
                <option key={option.value} value={option.value}>
                  {option.label}
                </option>
              ))}
            </select>
          </label>

          <label className="flex flex-col gap-2 text-sm">
            <span className="text-slate-300">
              Max % Away from High: {Number(maxAwayFromHigh).toFixed(0)}%
            </span>
            <input
              type="range"
              min={0}
              max={100}
              step={1}
              value={maxAwayFromHigh}
              onChange={(event) => setMaxAwayFromHigh(Number(event.target.value))}
              className="accent-cyan-500"
            />
          </label>

          <label className="flex flex-col gap-2 text-sm">
            <span className="text-slate-300">
              Max % Away from Low: {Number(maxAwayFromLow).toFixed(0)}%
            </span>
            <input
              type="range"
              min={0}
              max={400}
              step={1}
              value={maxAwayFromLow}
              onChange={(event) => setMaxAwayFromLow(Number(event.target.value))}
              className="accent-emerald-500"
            />
          </label>

          <label className="flex flex-col gap-2 text-sm">
            <span className="text-slate-300">Ticker contains</span>
            <input
              type="text"
              value={tickerSearch}
              onChange={(event) => setTickerSearch(event.target.value)}
              placeholder="e.g. RELIANCE, AAPL"
              className="rounded-md border border-slate-700 bg-slate-950 px-3 py-2 text-slate-100 outline-none focus:border-cyan-500"
            />
          </label>

          <label className="flex flex-col gap-2 text-sm">
            <span className="text-slate-300">Min current price</span>
            <input
              type="number"
              min={0}
              value={minPrice}
              onChange={(event) => setMinPrice(Number(event.target.value || 0))}
              className="rounded-md border border-slate-700 bg-slate-950 px-3 py-2 text-slate-100 outline-none focus:border-cyan-500"
            />
          </label>

          <div className="flex items-end">
            <button
              type="button"
              onClick={runScan}
              disabled={isLoading}
              className="w-full rounded-md bg-cyan-500 px-4 py-2 font-semibold text-slate-950 transition hover:bg-cyan-400 disabled:cursor-not-allowed disabled:opacity-60"
            >
              {isLoading ? "Running..." : "Run Scan"}
            </button>
          </div>
        </section>

        <section>
          <div className="mb-3 text-sm text-slate-400">
            Showing {filteredRows.length} of {rows.length} scanned tickers
          </div>
          <div className="grid grid-cols-1 gap-4 md:grid-cols-2 2xl:grid-cols-3">
            {filteredRows.map((row) => (
              <StockCardChart key={row.ticker} row={row} market={market} />
            ))}
          </div>

          {!isLoading && rows.length > 0 && filteredRows.length === 0 && (
            <div className="mt-6 rounded-md border border-amber-700 bg-amber-950/30 p-4 text-sm text-amber-300">
              No stocks match the current slider thresholds. Loosen filters and
              try again.
            </div>
          )}
        </section>
      </div>
    </div>
  );
}

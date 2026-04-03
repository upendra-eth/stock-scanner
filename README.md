# Local Stock Scanner (Rust + React)

Local stock scanning app with:

- Rust backend (`axum` + `rusqlite`) for fast scan + local SQLite storage
- React + Tailwind frontend for filters and chart grid
- Recharts visual overlays for exact 52-week high/low levels

## Project Layout

- `backend/` - Rust API server
- `frontend/` - React + Tailwind dashboard
- `backend/scanner.db` - local SQLite database created at runtime

## Backend API

- `POST /api/scan`
  - Body: `{ "market": "us" | "india", "universe": "top100" | "top500" }`
  - Fetches real daily candles from Yahoo Finance and only inserts missing dates into SQLite on reruns
  - Runs O(n) single-pass scan for each ticker's 52w high/low and distance metrics
- `GET /api/results`
  - Query params (optional): `market`, `universe`, `max_away_high`, `max_away_low`, `min_price`, `max_price`, `ticker`, `limit`
  - Returns scan rows with metrics + historical price arrays for chart rendering
- `GET /api/health`
  - Health check

## Run Locally

Open two terminals:

1) Start backend:

```bash
cd backend
cargo run
```

2) Start frontend:

```bash
cd frontend
npm install
npm run dev
```

Then open `http://127.0.0.1:5173`.

## Notes

- Price history is persisted in `daily_prices` and scan outputs in `scan_snapshots` inside `scanner.db`.
- Running scan again updates only new candles (existing dates are kept via upsert/ignore).
- Frontend and backend both support filtering by distance from highs/lows, ticker text, and min price.

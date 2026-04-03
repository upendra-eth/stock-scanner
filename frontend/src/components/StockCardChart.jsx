import {
  CartesianGrid,
  Label,
  Line,
  LineChart,
  ReferenceLine,
  ResponsiveContainer,
  Tooltip,
  XAxis,
  YAxis,
} from "recharts";

const CURRENCY = {
  us: "$",
  india: "₹",
};

function currencySymbol(market) {
  return CURRENCY[market] ?? "";
}

function formatMoney(value) {
  return Number(value).toFixed(2);
}

export default function StockCardChart({ row, market }) {
  const data = row.prices.map((price, idx) => ({ day: idx + 1, price }));
  const sym = currencySymbol(market);

  return (
    <div className="rounded-xl border border-slate-800 bg-slate-900/60 p-3 shadow-lg shadow-slate-950">
      <div className="mb-3 flex items-center justify-between">
        <h3 className="text-lg font-semibold text-slate-100">{row.ticker}</h3>
        <div className="text-right text-xs text-slate-300">
          <div>Current: {sym}{formatMoney(row.current_price)}</div>
          <div>Away High: {row.pct_away_high.toFixed(2)}%</div>
          <div>Away Low: {row.pct_away_low.toFixed(2)}%</div>
        </div>
      </div>

      <div className="h-56 w-full">
        <ResponsiveContainer width="100%" height="100%">
          <LineChart data={data}>
            <CartesianGrid strokeDasharray="3 3" stroke="#1e293b" />
            <XAxis dataKey="day" hide />
            <YAxis
              domain={["dataMin - 2", "dataMax + 2"]}
              tick={{ fill: "#94a3b8", fontSize: 11 }}
              width={56}
            />
            <Tooltip
              contentStyle={{
                backgroundColor: "#0f172a",
                border: "1px solid #334155",
                color: "#e2e8f0",
              }}
              labelStyle={{ color: "#cbd5e1" }}
              formatter={(value) => `${sym}${formatMoney(value)}`}
            />

            <ReferenceLine y={row.high_52w} stroke="#ef4444" strokeDasharray="5 5">
              <Label value={`52W High ${sym}${formatMoney(row.high_52w)}`} fill="#ef4444" position="insideTopLeft" fontSize={11} />
            </ReferenceLine>
            <ReferenceLine y={row.low_52w} stroke="#22c55e" strokeDasharray="5 5">
              <Label value={`52W Low ${sym}${formatMoney(row.low_52w)}`} fill="#22c55e" position="insideBottomLeft" fontSize={11} />
            </ReferenceLine>

            <Line type="monotone" dataKey="price" stroke="#38bdf8" dot={false} strokeWidth={2} />
          </LineChart>
        </ResponsiveContainer>
      </div>
    </div>
  );
}

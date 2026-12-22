import { useEffect, useMemo, useState } from "react";
import { core, type DatabaseSchema, type DbTable, type MemorySnapshot } from "./core";
import { locale, t } from "./i18n";

type Tab = "schema" | "diagram" | "data";
const categoryLabel: Record<string, string> = { preference: t("Sở thích"), personal: t("Cá nhân"), work: t("Công việc") };

/** Settings → Kho bộ nhớ → Xem cấu trúc DB: the app database (harness.sqlite3) as a schema
 *  list, a relation diagram, and the memories of the store in use. Structure only, no row data
 *  except memories. */
export function DatabaseView() {
  const [tab, setTab] = useState<Tab>("schema");
  const [schema, setSchema] = useState<DatabaseSchema | null>(null);
  const [memories, setMemories] = useState<MemorySnapshot | null>(null);
  const [error, setError] = useState("");

  async function load() {
    setError("");
    try {
      const [nextSchema, nextMemories] = await Promise.all([core.databaseSchema(), core.memorySnapshot().catch(() => null)]);
      setSchema(nextSchema); setMemories(nextMemories);
    } catch (cause) { setError(String(cause)); }
  }
  useEffect(() => { void load(); }, []);

  return (
    <div className="db-view">
      <div className="db-tabs" role="tablist" aria-label={t("Cấu trúc cơ sở dữ liệu")}>
        {([["schema", t("Lược đồ")], ["diagram", t("Sơ đồ quan hệ")], ["data", t("Dữ liệu bộ nhớ")]] as [Tab, string][]).map(([id, label]) =>
          <button key={id} role="tab" aria-selected={tab === id} className={tab === id ? "active" : ""} onClick={() => setTab(id)}>{label}</button>)}
        <button className="db-refresh" onClick={() => void load()}>{t("Tải lại")}</button>
      </div>
      {error && <p className="memory-error" role="alert">{error}</p>}
      {!schema && !error && <p role="status">{t("Đang đọc cơ sở dữ liệu…")}</p>}
      {schema && tab === "schema" && <SchemaList schema={schema} />}
      {schema && tab === "diagram" && <RelationDiagram tables={schema.tables} />}
      {tab === "data" && <MemoryData snapshot={memories} />}
    </div>
  );
}

function SchemaList({ schema }: { schema: DatabaseSchema }) {
  return <>
    <p className="db-path">{schema.path}{t(" · {0} bảng · ", schema.tables.length)}{schema.encrypted ? t("mã hoá SQLCipher (AES-256), khoá trong Windows Credential Manager") : t("chưa mã hoá")}</p>
    <div className="db-tables">
      {schema.tables.map((table) => <article key={table.name} className="db-table">
        <header><strong>{table.name}</strong><span>{table.rows.toLocaleString(locale)}{t(" dòng")}</span></header>
        <table>
          <thead><tr><th>{t("Cột")}</th><th>{t("Kiểu")}</th><th>{t("Ràng buộc")}</th></tr></thead>
          <tbody>{table.columns.map((column) => {
            const fk = table.foreignKeys.find((key) => key.column === column.name);
            return <tr key={column.name}>
              <td className="mono">{column.name}</td>
              <td className="mono">{column.type || "—"}</td>
              <td>{column.primaryKey && <span className="db-badge pk">PK</span>}{fk && <span className="db-badge fk">FK → {fk.table}.{fk.to}</span>}{column.notNull && !column.primaryKey && <span className="db-badge">NOT NULL</span>}</td>
            </tr>;
          })}</tbody>
        </table>
        {table.indexes.length > 0 && <small>Index: {table.indexes.join(", ")}</small>}
      </article>)}
    </div>
  </>;
}

const BOX_W = 186, HEAD = 26, ROW = 17, GAP_X = 52, GAP_Y = 22, PAD = 12;

/** Tables that take part in a foreign key are laid out left to right by how many links they
 *  are away from a table with none; standalone tables go in the last column. */
function RelationDiagram({ tables }: { tables: DbTable[] }) {
  const layout = useMemo(() => {
    const byName = new Map(tables.map((t) => [t.name, t]));
    const linked = new Set(tables.flatMap((t) => t.foreignKeys.length ? [t.name, ...t.foreignKeys.map((k) => k.table)] : []));
    const depth = new Map<string, number>();
    const depthOf = (name: string, seen = new Set<string>()): number => {
      if (depth.has(name)) return depth.get(name)!;
      if (seen.has(name)) return 0;
      seen.add(name);
      const keys = byName.get(name)?.foreignKeys.filter((k) => k.table !== name) ?? [];
      const value = keys.length ? 1 + Math.max(...keys.map((k) => depthOf(k.table, seen))) : 0;
      depth.set(name, value);
      return value;
    };
    const columns: string[][] = [];
    for (const table of tables) {
      const col = linked.has(table.name) ? depthOf(table.name) : -1;
      if (col >= 0) (columns[col] ??= []).push(table.name);
    }
    const standalone = tables.filter((t) => !linked.has(t.name)).map((t) => t.name);
    if (standalone.length) columns.push(standalone);
    const boxes = new Map<string, { x: number; y: number; h: number }>();
    let height = 0;
    columns.forEach((names, c) => {
      let y = PAD;
      for (const name of names) {
        const h = HEAD + ROW * (byName.get(name)?.columns.length ?? 0) + 6;
        boxes.set(name, { x: PAD + c * (BOX_W + GAP_X), y, h });
        y += h + GAP_Y;
      }
      height = Math.max(height, y);
    });
    return { boxes, width: PAD * 2 + columns.length * BOX_W + (columns.length - 1) * GAP_X, height: height + PAD, standaloneX: standalone.length ? PAD + (columns.length - 1) * (BOX_W + GAP_X) : null };
  }, [tables]);

  const links = tables.flatMap((table) => table.foreignKeys.map((key) => {
    const from = layout.boxes.get(table.name), to = layout.boxes.get(key.table);
    if (!from || !to) return null;
    const row = table.columns.findIndex((c) => c.name === key.column);
    const y1 = from.y + HEAD + ROW * row + ROW / 2;
    const targetRow = Math.max(0, tables.find((t) => t.name === key.table)?.columns.findIndex((c) => c.name === key.to) ?? 0);
    const y2 = to.y + HEAD + ROW * targetRow + ROW / 2;
    const leftward = to.x < from.x;
    const x1 = leftward ? from.x : from.x + BOX_W, x2 = leftward ? to.x + BOX_W : to.x;
    const bend = Math.max(30, Math.abs(x2 - x1) / 2);
    return { id: `${table.name}.${key.column}`, d: `M${x1},${y1} C${x1 + (leftward ? -bend : bend)},${y1} ${x2 + (leftward ? bend : -bend)},${y2} ${x2},${y2}` };
  })).filter((link): link is { id: string; d: string } => !!link);

  return <div className="db-diagram">
    <svg width={layout.width} height={layout.height + 18} viewBox={`0 0 ${layout.width} ${layout.height + 18}`} role="img" aria-label={t("Sơ đồ quan hệ giữa các bảng")}>
      <defs><marker id="db-arrow" viewBox="0 0 10 10" refX="9" refY="5" markerWidth="7" markerHeight="7" orient="auto-start-reverse"><path d="M0,0 L10,5 L0,10 z" className="db-arrow-head" /></marker></defs>
      {layout.standaloneX !== null && <text x={layout.standaloneX} y={layout.height + 12} className="db-note">{t("Bảng không có khoá ngoại")}</text>}
      {links.map((link) => <path key={link.id} d={link.d} className="db-link" markerEnd="url(#db-arrow)" />)}
      {tables.map((table) => {
        const box = layout.boxes.get(table.name);
        if (!box) return null;
        const keyColumns = new Set(table.foreignKeys.map((k) => k.column));
        return <g key={table.name} transform={`translate(${box.x},${box.y})`}>
          <rect width={BOX_W} height={box.h} rx="6" className="db-box" />
          <rect width={BOX_W} height={HEAD} rx="6" className="db-box-head" />
          <text x="10" y="17" className="db-box-title">{table.name}</text>
          <text x={BOX_W - 10} y="17" textAnchor="end" className="db-box-count">{table.rows}</text>
          {table.columns.map((column, i) => <text key={column.name} x="10" y={HEAD + ROW * i + 13} className={`db-col ${column.primaryKey ? "pk" : keyColumns.has(column.name) ? "fk" : ""}`}>
            {column.primaryKey ? "🔑 " : keyColumns.has(column.name) ? "↗ " : ""}{column.name}<tspan className="db-col-type"> {column.type.toLowerCase()}</tspan>
          </text>)}
        </g>;
      })}
    </svg>
    <p className="db-legend">{t("🔑 khoá chính · ↗ khoá ngoại (mũi tên chỉ tới bảng được tham chiếu) · số góc phải: số dòng")}</p>
  </div>;
}

function MemoryData({ snapshot }: { snapshot: MemorySnapshot | null }) {
  if (!snapshot) return <p>{t("Chưa có kho bộ nhớ đang dùng.")}</p>;
  const store = snapshot.store === "database" ? t("Kho DB của app (bảng memories)") : snapshot.store === "obsidian" ? t("Kho Obsidian (LimMemory/facts)") : t("Chưa có kho");
  const groups = new Map<string, typeof snapshot.records>();
  for (const record of snapshot.records) (groups.get(record.category) ?? groups.set(record.category, []).get(record.category)!).push(record);
  return <>
    <p className="db-path">{store}{t(" · {0} ghi nhớ đang dùng, {1} đã quên", snapshot.records.filter((r) => r.status === "active").length, snapshot.records.filter((r) => r.status !== "active").length)}</p>
    {snapshot.records.length === 0 && <p>{t("Chưa có ghi nhớ nào. Sau mỗi câu trả lời hoàn tất, Lim tự trích điều cần nhớ khi model rảnh.")}</p>}
    {[...groups].map(([category, records]) => <section key={category} className="db-memory-group">
      <h3>{categoryLabel[category] ?? category} <span>{records.length}</span></h3>
      {records.map((record) => <article key={record.id} className={`db-memory ${record.status !== "active" ? "retracted" : ""}`}>
        <header><strong>{record.title}</strong>{record.pinned && <span className="db-badge pk">Ghim</span>}{record.status !== "active" && <span className="db-badge">{t("Đã quên")}</span>}</header>
        <p>{record.content}</p>
        <small>{t("Cập nhật {0} · {1} nguồn từ {2} phiên · {3} phiên bản cũ", new Date(record.updatedAt).toLocaleString(locale), record.sources.length, new Set(record.sources.map((s) => s.sessionId)).size, record.history.length)}</small>
      </article>)}
    </section>)}
  </>;
}

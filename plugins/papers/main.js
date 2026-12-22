// Scientific papers for Open Harness (Plugin API v1).
// Crossref (published works), arXiv (preprints) and DataCite (Zenodo and other repositories):
// open APIs, no key. Citations are built here from the record, never by the model.

const CROSSREF = "https://api.crossref.org";
const DATACITE = "https://api.datacite.org";
const ARXIV = "https://export.arxiv.org";
const MAX_CITED = 10;

const clip = (text, limit) => (text.length > limit ? text.slice(0, limit).trimEnd() + "…" : text);
const ENTITIES = { amp: "&", lt: "<", gt: ">", quot: '"', apos: "'", nbsp: " ", ndash: "–", mdash: "—", rsquo: "’", lsquo: "‘", rdquo: "”", ldquo: "“" };
const decode = (text) => text.replace(/&(#x[0-9a-f]+|#\d+|\w+);/gi, (whole, name) => {
  if (name[0] !== "#") return ENTITIES[name.toLowerCase()] ?? whole;
  const code = /^#x/i.test(name) ? parseInt(name.slice(2), 16) : Number(name.slice(1));
  return code > 0 && code <= 0x10ffff ? String.fromCodePoint(code) : whole;
});
/** Plain text of a field that may hold tags and entities, some of them escaped twice. */
const plain = (value) => decode(decode(String(value ?? "")).replace(/<\/?[a-z][^<>]*>/gi, " ")).replace(/\s+/g, " ").trim();

// ── Requests ────────────────────────────────────────────────────────────────

function get(url, source, missing) {
  const reply = host.http.fetch(url);
  if (reply.ok) return reply.body;
  if (reply.status === 404 || (missing && reply.status === 400)) throw new Error(missing || `${source} không có kết quả.`);
  if (reply.status === 429 || reply.status === 403) throw new Error(`${source} đang giới hạn lượt gọi. Đợi khoảng một phút rồi thử lại.`);
  if (reply.status >= 500) throw new Error(`${source} đang gặp sự cố (HTTP ${reply.status}). Thử lại sau.`);
  throw new Error(`${source} trả về HTTP ${reply.status}.`);
}

function json(url, source, missing) {
  try {
    return JSON.parse(get(url, source, missing));
  } catch (error) {
    if (error instanceof SyntaxError) throw new Error(`${source} trả dữ liệu không đọc được.`);
    throw error;
  }
}

// ── Records ─────────────────────────────────────────────────────────────────
// { kind, title, authors: [{ family, given } | { name }], year, venue, publisher, volume, issue,
//   pages, doi, arxiv, abstract, cited, retracted }

const KINDS = {
  "journal-article": "article", "proceedings-article": "conference", "book-chapter": "chapter", "book-part": "chapter", "book-section": "chapter",
  book: "book", monograph: "book", "edited-book": "book", "reference-book": "book", dissertation: "thesis", report: "report", "posted-content": "preprint",
};

function fromCrossref(work) {
  const people = (work.author && work.author.length ? work.author : work.editor) || [];
  return {
    kind: KINDS[work.type] || "misc",
    title: plain((work.title || [])[0]) || "(không có tên)",
    authors: people.map((a) => (a.family ? { family: plain(a.family), given: plain(a.given) } : { name: plain(a.name) })).filter((a) => a.family || a.name),
    year: work.issued?.["date-parts"]?.[0]?.[0] || null,
    venue: plain((work["container-title"] || [])[0] || work.event?.name),
    publisher: plain(work.publisher || work.institution?.[0]?.name),
    volume: plain(work.volume),
    issue: plain(work.issue),
    pages: plain(work.page || work["article-number"]),
    doi: work.DOI,
    abstract: plain(work.abstract).replace(/^abstract[:.\s]+/i, ""),
    cited: work["is-referenced-by-count"],
    retracted: (work["updated-by"] || []).some((update) => update.type === "retraction") || /^retracted\b/i.test(plain((work.title || [])[0])),
  };
}

function fromDatacite(data) {
  const kinds = { journalarticle: "article", conferencepaper: "conference", bookchapter: "chapter", book: "book", dissertation: "thesis", report: "report", preprint: "preprint" };
  const container = data.container || {};
  return {
    kind: kinds[String(data.types?.resourceTypeGeneral || "").toLowerCase()] || "misc",
    title: plain(data.titles?.[0]?.title) || "(không có tên)",
    authors: (data.creators || []).map((c) => (c.familyName && c.givenName ? { family: plain(c.familyName), given: plain(c.givenName) } : { name: plain(c.name) })).filter((a) => a.family || a.name),
    year: data.publicationYear || null,
    venue: plain(container.title),
    publisher: plain(data.publisher?.name || data.publisher),
    volume: plain(container.volume),
    issue: plain(container.issue),
    pages: container.firstPage ? plain(container.firstPage) + (container.lastPage ? `-${plain(container.lastPage)}` : "") : "",
    doi: data.doi,
    abstract: plain((data.descriptions || []).find((d) => d.descriptionType === "Abstract")?.description),
  };
}

/** arXiv gives names as one string: the family name is the last word, with its particles. */
function splitName(name) {
  const words = plain(name).split(" ");
  if (words.length < 2) return { name: words[0] };
  let suffix = "";
  if (/^(jr|sr|ii|iii|iv)\.?$/i.test(words.at(-1)) && words.length > 2) suffix = " " + words.pop();
  let start = words.length - 1;
  while (start > 1 && /^(van|von|der|den|de|del|della|di|da|dos|du|la|le|ter|ten|bin|al|el)$/.test(words[start - 1])) start--;
  return { family: words.slice(start).join(" ") + suffix, given: words.slice(0, start).join(" ") };
}

function fromArxiv(xml) {
  return xml.split(/<entry>/).slice(1).map((entry) => {
    const field = (name) => plain(entry.match(new RegExp(`<${name}(?:\\s[^>]*)?>([\\s\\S]*?)</${name}>`))?.[1]);
    return {
      kind: "preprint",
      title: field("title"),
      authors: [...entry.matchAll(/<name>([\s\S]*?)<\/name>/g)].map((match) => splitName(match[1])),
      year: Number(field("published").slice(0, 4)) || null,
      venue: "arXiv",
      publisher: "arXiv",
      doi: field("arxiv:doi") || "",
      arxiv: (field("id").match(/arxiv\.org\/abs\/(.+?)(?:v\d+)?$/) || [])[1],
      abstract: field("summary"),
      note: field("arxiv:journal_ref"),
    };
  }).filter((paper) => paper.arxiv && paper.title);
}

// ── Identifiers ─────────────────────────────────────────────────────────────

/** `{ doi }` or `{ arxiv }` of a DOI, arXiv id or link to either; null when it is neither. */
function identify(value) {
  const text = decodeURIComponentSafe(String(value || "").trim());
  const arxiv = text.match(/(?:arxiv\.org\/(?:abs|pdf|html)\/|arxiv[:.]\s*)((?:\d{4}\.\d{4,5})|(?:[a-z-]+(?:\.[A-Z]{2})?\/\d{7}))/i) || text.match(/^(\d{4}\.\d{4,5}|[a-z-]+(?:\.[A-Z]{2})?\/\d{7})(?:v\d+)?$/);
  if (arxiv) return { arxiv: arxiv[1] };
  let doi = text.match(/10\.\d{4,9}\/[^\s"<>]+/)?.[0];
  if (!doi) return null;
  // Punctuation of the sentence around it, not of the DOI: 10.1016/S0140-6736(97)11096-0 keeps its brackets.
  for (;;) {
    const last = doi.at(-1);
    const open = doi.split("(").length, close = doi.split(")").length;
    if (/[.,;:'\]}*]/.test(last) || (last === ")" && close > open)) doi = doi.slice(0, -1);
    else return { doi };
  }
}

function decodeURIComponentSafe(text) {
  try { return decodeURIComponent(text); } catch { return text; }
}

/** Several arXiv papers in one request, by id. */
function arxivPapers(ids) {
  if (!ids.length) return new Map();
  const found = fromArxiv(get(`${ARXIV}/api/query?id_list=${ids.map(encodeURIComponent).join(",")}&max_results=${ids.length}`, "arXiv", "arXiv không có các mã này."));
  return new Map(found.map((paper) => [paper.arxiv, paper]));
}

function lookup(id, arxiv = (key) => arxivPapers([key])) {
  const key = identify(id);
  if (!key) throw new Error(`"${clip(String(id), 80)}" không phải DOI hay mã arXiv. Ví dụ đúng: 10.1038/nature14539 hoặc arXiv:1706.03762. Chưa biết mã thì dùng papers_search.`);
  if (key.arxiv) {
    const paper = arxiv(key.arxiv).get(key.arxiv);
    if (!paper) throw new Error(`Không có bài arXiv:${key.arxiv}. Kiểm tra lại mã.`);
    return paper;
  }
  const missing = `Không có DOI ${key.doi} trong Crossref và DataCite. Kiểm tra lại DOI, hoặc tìm bằng papers_search.`;
  const at = encodeURIComponent(key.doi);
  let work;
  try {
    work = json(`${CROSSREF}/works/${at}`, "Crossref", missing).message;
  } catch (error) {
    // Not registered with Crossref: DataCite holds Zenodo, Figshare and many universities.
    if (error.message !== missing) throw error;
    return fromDatacite(json(`${DATACITE}/dois/${at}`, "DataCite", missing).data.attributes);
  }
  return fromCrossref(work);
}

// ── Search ──────────────────────────────────────────────────────────────────

function searchCrossref(query, from, rows) {
  const fields = "DOI,title,author,issued,container-title,publisher,type,abstract,is-referenced-by-count,updated-by";
  const filter = from ? `&filter=from-pub-date:${from}` : "";
  const found = json(`${CROSSREF}/works?query.bibliographic=${encodeURIComponent(query)}&rows=${rows}&select=${fields}${filter}`, "Crossref");
  return (found.message?.items || []).filter((work) => work.title?.length).map(fromCrossref);
}

const STOP = new Set("a an and are as at by for from in into is of on or the to using via with".split(" "));

function searchArxiv(query, from, rows) {
  const words = [...new Set(query.toLowerCase().match(/[\p{L}\p{N}-]+/gu) || [])].filter((word) => !STOP.has(word) && word.length > 1).slice(0, 10);
  if (!words.length) return [];
  const years = from ? ` AND submittedDate:[${from}01010000 TO 299912312359]` : "";
  // One request (arXiv asks for at most one every three seconds): the exact title, or every word.
  const search = `(ti:"${query.replace(/["\\]/g, " ").trim()}" OR (${words.map((word) => `all:${word}`).join(" AND ")}))${years}`;
  return fromArxiv(get(`${ARXIV}/api/query?search_query=${encodeURIComponent(search)}&max_results=${rows}&sortBy=relevance`, "arXiv"));
}

function search(args) {
  const query = String(args.query || "").replace(/\s+/g, " ").trim();
  if (query.length < 2 || query.length > 300) throw new Error("Nhập từ khoá từ 2 đến 300 ký tự.");
  if (identify(query) && !/\s/.test(query)) return details(lookup(query));
  const year = Number(args.from_year);
  const from = year >= 1800 && year <= 2100 ? Math.floor(year) : 0;
  const source = ["crossref", "arxiv"].includes(args.source) ? args.source : "all";
  const lists = [], failed = [];
  for (const [name, label, run] of [["arxiv", "arXiv", searchArxiv], ["crossref", "Crossref", searchCrossref]]) {
    if (source !== "all" && source !== name) continue;
    try { lists.push(run(query, from, source === "all" ? 4 : 8)); } catch (error) { failed.push({ label, message: error.message }); }
  }
  if (!lists.length) throw new Error(failed.map((item) => item.message).join(" "));
  // One of each in turn, a paper both have only once.
  const seen = new Set(), papers = [];
  for (let i = 0; i < Math.max(...lists.map((list) => list.length)); i++) {
    for (const list of lists) {
      const paper = list[i];
      const key = paper?.title.toLowerCase().replace(/[^\p{L}\p{N}]+/gu, "");
      if (paper && !seen.has(key)) { seen.add(key); papers.push(paper); }
    }
  }
  const notes = failed.map((item) => `Thiếu kết quả ${item.label}: ${item.message}`);
  if (!papers.length) return ["Không tìm thấy bài nào. Thử từ khoá tiếng Anh ngắn hơn, hoặc bỏ giới hạn năm.", ...notes].join("\n");
  const lines = papers.slice(0, 8).map((paper, index) => `${index + 1}. ${summary(paper)}${paper.abstract ? `\n   Tóm tắt: ${clip(paper.abstract, 280)}` : ""}`);
  return [...lines, ...notes, "Chỉ dùng các bài ở trên, kèm liên kết của bài. Cần trích dẫn thì gọi papers_cite với các ID."].join("\n");
}

// ── Output ──────────────────────────────────────────────────────────────────

const idOf = (paper) => (paper.arxiv ? `arXiv:${paper.arxiv}` : paper.doi);
const linkOf = (paper) => (paper.arxiv && !paper.doi ? `https://arxiv.org/abs/${paper.arxiv}` : `https://doi.org/${paper.doi}`);
const fullName = (author) => author.name || [author.given, author.family].filter(Boolean).join(" ");

function names(authors, most) {
  if (!authors.length) return "Không rõ tác giả";
  return authors.slice(0, most).map(fullName).join(", ") + (authors.length > most ? ` và ${authors.length - most} người khác` : "");
}

function summary(paper) {
  const about = [names(paper.authors, 3), paper.year || "không rõ năm", paper.venue || paper.publisher, paper.cited ? `${paper.cited} lượt trích dẫn` : ""].filter(Boolean).join(" · ");
  return `${paper.title}${paper.retracted ? " [ĐÃ BỊ RÚT]" : ""}\n   ${about}\n   ID: ${idOf(paper)} · ${linkOf(paper)}`;
}

function details(paper) {
  return [
    paper.title,
    paper.retracted ? "CẢNH BÁO: bài này đã bị rút (retracted)." : "",
    `Tác giả: ${names(paper.authors, 20)}`,
    `Năm: ${paper.year || "không rõ"}`,
    paper.venue ? `Nơi đăng: ${paper.venue}${paper.volume ? `, tập ${paper.volume}` : ""}${paper.issue ? `, số ${paper.issue}` : ""}${paper.pages ? `, trang ${paper.pages}` : ""}` : "",
    paper.note ? `Đã đăng ở: ${paper.note}` : "",
    paper.publisher && paper.publisher !== paper.venue ? `Nhà xuất bản: ${paper.publisher}` : "",
    paper.cited ? `Số lượt trích dẫn (Crossref): ${paper.cited}` : "",
    `ID: ${idOf(paper)}`,
    `Liên kết: ${linkOf(paper)}`,
    paper.abstract ? `Tóm tắt: ${clip(paper.abstract, 3000)}` : "Không có tóm tắt trong dữ liệu.",
  ].filter(Boolean).join("\n");
}

// "AJ" and "A.J." are two initials, "Anna" is one.
const initials = (given) => (given || "").replace(/\.(?=\S)/g, ". ").replace(/(?<![\p{L}-])\p{Lu}{2,3}(?![\p{L}.])/gu, (letters) => [...letters].join(" ")).split(/\s+/).filter(Boolean)
  .map((part) => part.split("-").filter(Boolean).map((piece) => [...piece][0].toUpperCase() + ".").join("-")).join(" ");
const pageRange = (pages) => pages.replace(/\s*[-–—]+\s*/g, "–");
const sentence = (text) => (/[.!?]$/.test(text) ? text : text + ".");

function ieee(paper) {
  const people = paper.authors.map((a) => a.name || [initials(a.given), a.family].filter(Boolean).join(" "));
  const by = people.length > 6 ? `${people[0]} et al.` : people.length > 2 ? `${people.slice(0, -1).join(", ")}, and ${people.at(-1)}` : people.join(" and ");
  const start = by ? by + ", " : "";
  const year = paper.year || "n.d.";
  const pages = paper.pages ? `${/[-–—,]/.test(paper.pages) ? "pp." : "p."} ${pageRange(paper.pages)}` : "";
  const doi = paper.doi ? `doi: ${paper.doi}` : "";
  const end = (parts) => parts.filter(Boolean).join(", ") + ".";
  if (paper.kind === "book") return `${start}*${paper.title}*. ${end([paper.publisher, year, doi])}`;
  const title = `${start}"${paper.title}${/[!?]$/.test(paper.title) ? "" : ","}" `;
  if (paper.arxiv) return title + end([`${year}, *arXiv:${paper.arxiv}*`, doi]);
  if (paper.kind === "article") return title + end([paper.venue && `*${paper.venue}*`, paper.volume && `vol. ${paper.volume}`, paper.issue && `no. ${paper.issue}`, pages, year, doi]);
  if (paper.kind === "conference" || paper.kind === "chapter") return title + end([paper.venue && `in *${paper.venue}*`, paper.kind === "chapter" && paper.publisher, year, pages, doi]);
  if (paper.kind === "thesis") return title + end(["dissertation", paper.publisher, year, doi]);
  return title + end([paper.venue || paper.publisher, year, doi]);
}

function apa(paper) {
  const people = paper.authors.map((a) => a.name || [a.family, initials(a.given)].filter(Boolean).join(", "));
  const by = people.length > 20 ? `${people.slice(0, 19).join(", ")}, … ${people.at(-1)}`
    : people.length > 1 ? `${people.slice(0, -1).join(", ")}, & ${people.at(-1)}` : people[0] || "";
  const date = `(${paper.year || "n.d."}).`;
  const link = linkOf(paper);
  // Without an author the title takes the author's place.
  const head = (title) => (by ? `${sentence(by)} ${date} ${sentence(title)}` : `${sentence(title)} ${date}`);
  const pages = paper.pages ? pageRange(paper.pages) : "";
  if (paper.arxiv) return `${head(`*${paper.title}* (arXiv:${paper.arxiv})`)} arXiv. ${link}`;
  if (paper.kind === "article") {
    const place = [paper.venue && `*${paper.venue}*`, paper.volume && `*${paper.volume}*${paper.issue ? `(${paper.issue})` : ""}`, pages].filter(Boolean).join(", ");
    return `${head(paper.title)} ${place ? place + ". " : ""}${link}`;
  }
  if (paper.kind === "conference" || paper.kind === "chapter") {
    const place = paper.venue ? `In *${paper.venue}*${pages ? ` (${pages.includes("–") ? "pp." : "p."} ${pages})` : ""}. ` : "";
    return `${head(paper.title)} ${place}${paper.publisher ? sentence(paper.publisher) + " " : ""}${link}`;
  }
  return `${head(`*${paper.title}*`)} ${paper.publisher ? sentence(paper.publisher) + " " : ""}${link}`;
}

const latex = (text) => text.replace(/[\\{}]/g, "").replace(/([&%$#_])/g, "\\$1").replace(/~/g, "\\textasciitilde{}").replace(/\^/g, "\\textasciicircum{}");

function bibtex(paper, used) {
  const first = paper.authors[0];
  const ascii = (text) => text.normalize("NFD").replace(/[đĐ]/g, "d").replace(/[^A-Za-z0-9]/g, "").toLowerCase();
  const word = paper.title.split(/\s+/).map(ascii).find((item) => item.length > 3 && !STOP.has(item)) || "";
  const base = `${ascii(first ? first.family || first.name : "anon").slice(0, 20) || "anon"}${paper.year || ""}${word}`;
  let key = base;
  for (let i = 0; used.has(key); i++) key = base + String.fromCharCode(97 + i);
  used.add(key);
  const type = { article: "article", conference: "inproceedings", chapter: "incollection", book: "book", thesis: "phdthesis", report: "techreport" }[paper.kind] || "misc";
  // Styles lower-case titles: braces keep names such as {BERT}.
  const title = latex(paper.title).split(" ").map((item) => item.replace(/[\p{L}\p{N}-]*[\p{L}\p{N}]\p{Lu}[\p{L}\p{N}-]*/gu, "{$&}")).join(" ");
  const fields = {
    title,
    author: paper.authors.map((a) => (a.family ? [a.family, a.given].filter(Boolean).map(latex).join(", ") : `{${latex(a.name)}}`)).join(" and "),
    [type === "article" ? "journal" : "booktitle"]: ["article", "inproceedings", "incollection"].includes(type) ? latex(paper.venue || "") : "",
    year: paper.year ? String(paper.year) : "",
    volume: paper.volume || "",
    number: paper.issue || "",
    pages: (paper.pages || "").replace(/\s*[-–—]+\s*/g, "--"),
    [type === "phdthesis" ? "school" : type === "techreport" ? "institution" : "publisher"]: paper.arxiv ? "" : latex(paper.publisher || ""),
    eprint: paper.arxiv || "",
    archiveprefix: paper.arxiv ? "arXiv" : "",
    doi: paper.doi || "",
    url: linkOf(paper),
  };
  return `@${type}{${key},\n${Object.entries(fields).filter(([, value]) => value).map(([name, value]) => `  ${name} = {${value}}`).join(",\n")}\n}`;
}

function cite(args) {
  const given = Array.isArray(args.ids) ? args.ids.map(String) : String(args.ids || "").split(/[;,]?\s+|[;,](?=\s*(?:10\.\d{4}|arxiv|\d{4}\.\d{4}|https?:))/i);
  const ids = [...new Set(given.map((id) => id.trim()).filter((id) => id && !/^(arxiv|doi):?$/i.test(id)))];
  if (!ids.length) throw new Error("Nhập ít nhất một DOI hoặc mã arXiv.");
  if (ids.length > MAX_CITED) throw new Error(`Mỗi lần tạo tối đa ${MAX_CITED} trích dẫn.`);
  const style = String(args.style || "ieee").toLowerCase();
  if (!["ieee", "apa", "bibtex"].includes(style)) throw new Error("Kiểu trích dẫn là ieee, apa hoặc bibtex.");
  const papers = [], failed = [];
  let preprints;
  const arxiv = () => (preprints ??= arxivPapers([...new Set(ids.map((id) => identify(id)?.arxiv).filter(Boolean))]));
  for (const id of ids) {
    try { papers.push(lookup(id, arxiv)); } catch (error) { failed.push(`Chưa tạo được cho ${clip(id, 80)}: ${error.message}`); }
  }
  if (!papers.length) throw new Error(failed.join("\n"));
  const used = new Set();
  let list;
  if (style === "bibtex") list = "```bibtex\n" + papers.map((paper) => bibtex(paper, used)).join("\n\n") + "\n```";
  else if (style === "ieee") list = papers.map((paper, index) => (papers.length > 1 ? `[${index + 1}] ` : "") + ieee(paper)).join("\n\n");
  // An APA list is in alphabetical order.
  else list = papers.map(apa).sort((a, b) => (a.toLowerCase() < b.toLowerCase() ? -1 : 1)).join("\n\n");
  const warnings = papers.filter((paper) => paper.retracted).map((paper) => `CẢNH BÁO: "${clip(paper.title, 100)}" đã bị rút, không nên trích dẫn.`);
  // IEEE entries name the DOI without its address: give the links apart, for whoever checks them.
  const links = style === "ieee" ? [`Liên kết để kiểm tra (không thuộc trích dẫn): ${papers.map(linkOf).join(" , ")}`] : [];
  return [`Chép nguyên văn phần dưới, không sửa:`, list, ...links, ...warnings, ...failed].join("\n\n");
}

export function tool(name, args) {
  if (name === "papers_search") return search(args);
  if (name === "papers_get") return details(lookup(args.id));
  if (name === "papers_cite") return cite(args);
  throw new Error(`Không có tool ${name}.`);
}

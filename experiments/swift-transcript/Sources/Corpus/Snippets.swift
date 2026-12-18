// Original examples for the transcript benchmark. They are inert source text.
struct Snippet: Sendable {
    let language: String
    let alias: String
    let tiny: String
    let reply: String
    let unfinished: String

    static let primary = [
        Snippet(
            language: "swift", alias: "Swift filename=Report.swift",
            tiny: #"let status = "✅ \(count)""#,
            reply: ##"""
                import Foundation

                /// One line per station, sorted by the peak reading.
                struct Reading: Codable, Sendable {
                    let station: String
                    let value: Double
                    let time: Date
                }

                actor Report {
                    private var peaks: [String: Reading] = [:]

                    func ingest<S: Sequence>(_ batch: S) where S.Element == Reading {
                        for item in batch where item.value.isFinite {
                            if let previous = peaks[item.station], previous.value >= item.value {
                                continue
                            }
                            peaks[item.station] = item
                        }
                    }

                    func summary(limit: Int = 10) -> [String] {
                        let sorted = peaks.values.sorted { $0.value > $1.value }
                        return sorted.prefix(max(0, limit)).map { item in
                            let icon = item.value > 30.5 ? "🌡️" : "☁️"
                            return "\(icon) \(item.station): \(item.value) °C"
                        }
                    }
                }

                // The raw literal keeps the quotation marks.
                let label = #"station "東京""#
                """##,
            unfinished: #"/* outer /* nested */ 🌐 */ let line = "row \(index): \""#),
        Snippet(
            language: "rust", alias: "rs",
            tiny: #"let ok = matches!(result, Ok(_));"#,
            reply: ##"""
                use std::collections::BTreeMap;

                #[derive(Debug, PartialEq)]
                struct Reading<'a> {
                    station: &'a str,
                    value: f64,
                }

                /// Keep the first occurrence of the highest temperature.
                fn peaks<'a>(rows: &'a [Reading<'a>]) -> BTreeMap<&'a str, &'a Reading<'a>> {
                    let mut best = BTreeMap::new();
                    for row in rows.iter().filter(|r| r.value.is_finite()) {
                        let previous = best.entry(row.station).or_insert(row);
                        if row.value > previous.value {
                            *previous = row;
                        }
                    }
                    best
                }

                #[test]
                fn preserves_station_names() {
                    let station = r#"東京 "北""#;
                    let first = Reading { station, value: -0.125_f64 };
                    let rows = [first, Reading { station, value: 2.5e1 }];
                    let result = peaks(&rows);
                    assert_eq!(result[station].value, 25.0, "expected a warmer day 🌤");
                }
                """##,
            unfinished: ##"/* rain /* 🌧 */ */ let μ = r#"half quoted""##),
        Snippet(
            language: "typescript", alias: "ts title=summary",
            tiny: "export const ids = new Set<string>();",
            reply: #"""
                export type Reading = Readonly<{
                  station: string;
                  value: number;
                  time?: Date;
                }>;

                type Report<T> =
                  | { ok: true; rows: T[] }
                  | { ok: false; reason: string };

                /** Skip malformed station IDs and collect the first peak per station. */
                export function peaks<T extends Reading>(input: Iterable<T>): Report<T> {
                  const best = new Map<string, T>();
                  for (const row of input) {
                    if (!/^[\p{L}\d-]+$/u.test(row.station)) continue;
                    if (!Number.isFinite(row.value)) {
                      return { ok: false, reason: `Invalid reading at ${row.station} ⚠️` };
                    }
                    const high = best.get(row.station)?.value ?? -Infinity;
                    if (row.value > high) best.set(row.station, row);
                  }
                  return { ok: true, rows: [...best.values()] };
                }
                """#,
            unfinished: #"type Label = `🌊-${string}`; const x = `${rows.map(r => r?.id"#),
        Snippet(
            language: "javascript", alias: "mjs",
            tiny: "const title = row.name ?? '🌎';",
            reply: #"""
                // Consume successive readings from an async iterator.
                export class Counter {
                  #counts = new Map();

                  async add(stream, { signal } = {}) {
                    for await (const { station, value } of stream) {
                      if (signal?.aborted) return;
                      const key = station.trim().replace(/\s+/g, " ");
                      if (key && Number.isFinite(value)) {
                        this.#counts.set(key, (this.#counts.get(key) ?? 0) + 1);
                      }
                    }
                  }

                  *lines() {
                    for (const [name, n] of this.#counts) {
                      yield `☀️ ${name}: ${n} ${n === 1 ? "reading" : "readings"}`;
                    }
                  }

                  reset() {
                    this.#counts.clear();
                  }
                }
                """#,
            unfinished: #"const label = `☃️ ${name ?? `row-${index}"#),
        Snippet(
            language: "python", alias: "PY",
            tiny: #"total = sum(r.value for r in rows)"#,
            reply: ##"""
                from collections.abc import Iterable, Iterator
                from dataclasses import dataclass
                from math import isfinite

                @dataclass(frozen=True, slots=True)
                class Reading:
                    station: str
                    value: float

                def format_peaks(rows: Iterable[Reading], *, unit: str = "°C") -> Iterator[str]:
                    """Yield a summary in station order.
                    Invalid readings do not affect the result.
                    """
                    best: dict[str, float] = {}
                    for row in rows:
                        if not isfinite(row.value):
                            continue
                        best[row.station] = max(best.get(row.station, -float("inf")), row.value)

                    for key, value in sorted(best.items()):
                        # Retain names like Zürich and 東京.
                        marker = "🔥" if value >= 35.0 else "🌧"
                        yield f"{marker} {key}: {value:+.2f} {unit}"
                """##,
            unfinished: #"heading = f"résumé 🌱 {row['name']!r:>12"#),
    ]
}

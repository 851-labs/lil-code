import Foundation
import RuneHighlights
import SourceHighlights
import SwiftRune

typealias Work = () throws -> Int

private struct Trial {
    let sample: Fixture
    let phase: String
    let units: Int
    // Either all four engines, or V1 and V2 alone for the two Swift-only
    // diagnostics where there is no equivalent in the Rust package.
    let work: [Work]
}

private func trials(_ engines: Engines, _ samples: [Fixture]) throws -> [Trial] {
    guard MemoryLayout<Positioned>.stride == 32, MemoryLayout<NamedHighlight>.stride == 32,
          MemoryLayout<WasmToken>.stride == 32, MemoryLayout<RuneToken>.stride == 32,
          MemoryLayout<Highlight>.stride == 8, MemoryLayout<SwiftSpan>.stride == 8
    else { throw CheckError.badInputs }
    var named = [Trial](), display = [Trial](), regions = [Trial](), raw = [Trial](), compact = [Trial]()
    for sample in samples {
        let text = sample.text, tag = sample.language
        if sample.markdown {
            let n = try engines.checkDisplay(sample, indexed: false)
            display.append(Trial(sample: sample, phase: "display", units: n, work: [
                { try engines.rustReply(text).count },
                { try engines.firstReply(text).count },
                { try engines.directReply(text).count },
                { try engines.wasmReply(text).count },
            ]))
            guard try engines.checkDisplay(sample, indexed: true) == n else { throw CheckError.mismatch(sample.id) }
            regions.append(Trial(sample: sample, phase: "regions", units: n, work: [
                { try engines.rustReply(text, indexed: true).count },
                { try engines.firstReply(text, indexed: true).count },
                { try engines.directReply(text, indexed: true).count },
                { try engines.wasmReply(text, indexed: true).count },
            ]))
        } else {
            let n = try engines.compare(text, tag, sample.id)
            if n == 0 && sample.group != "controls" && sample.group != "partial" {
                throw CheckError.mismatch("empty " + sample.id)
            }
            let count = try engines.direct.rawCount(text, language: tag)
            named.append(Trial(sample: sample, phase: "named", units: n, work: [
                { try engines.rust.highlight(text, language: tag).count },
                { try engines.firstNamed(text, tag).count },
                { try engines.directNamed(text, tag).count },
                { try engines.wasm.highlight(text, language: tag).count },
            ]))
            raw.append(Trial(sample: sample, phase: "runs", units: count, work: [
                { try engines.first.highlightRaw(text, language: tag) },
                { try engines.direct.rawCount(text, language: tag) },
            ]))
            compact.append(Trial(sample: sample, phase: "compact", units: n, work: [
                { try engines.first.highlight(text, language: tag).count },
                { try engines.direct.highlight(text, language: tag).count },
            ]))
        }
    }
    guard named.count == 249, display.count == 197 else { throw CheckError.badInputs }
    return named + display + compact + raw + regions
}

private struct Timing {
    let round: Int
    let trial: Int
    let order: String
    let values: SIMD4<UInt64>
}

@inline(never)
private func time(_ body: Work, _ units: Int) throws -> UInt64 {
    let start = DispatchTime.now().uptimeNanoseconds
    let n = try body()
    let elapsed = DispatchTime.now().uptimeNanoseconds - start
    guard n == units else { throw CheckError.unexpectedCount }
    return elapsed
}

func measure(_ engines: Engines, inputs: URL, rounds: Int) throws {
    let jobs = try trials(engines, fixtures(inputs))
    let four = permutations([0, 1, 2, 3])
    let two = [[0, 1], [1, 0]]
    var values = [Timing]()
    values.reserveCapacity(rounds * jobs.count)
    // A 24-round block uses each possible ordering exactly once per
    // four-way case. Vary the starting point between successive inputs.
    for round in -8..<rounds {
        try autoreleasepool {
            for (i, job) in jobs.enumerated() {
                let all = job.work.count == 4
                let orders = all ? four : two
                let order = orders[((round + 24) * 5 + i) % orders.count]
                var times = SIMD4<UInt64>.zero
                for j in order {
                    let engine = all ? j : j + 1
                    times[engine] = try time(job.work[j], job.units)
                }
                if round >= 0 {
                    let names = all ? ["r", "1", "2", "w"] : ["1", "2"]
                    let label = order.map { names[$0] }.joined()
                    values.append(Timing(round: round, trial: i, order: label, values: times))
                }
            }
        }
    }
    print("round,phase,id,group,language,bytes,units,order,rust_ns,v1_ns,v2_ns,wasm_ns")
    for item in values {
        let job = jobs[item.trial]
        let f = job.sample, t = item.values
        let rust = job.work.count == 4 ? String(t[0]) : ""
        let wasm = job.work.count == 4 ? String(t[3]) : ""
        let row = "\(item.round),\(job.phase),\(f.id),\(f.group),\(f.language),\(f.text.utf8.count),\(job.units)"
        print(row + ",\(item.order),\(rust),\(t[1]),\(t[2]),\(wasm)")
    }
}

private func permutations(_ values: [Int]) -> [[Int]] {
    if values.isEmpty { return [[]] }
    return values.flatMap { n in permutations(values.filter { $0 != n }).map { [n] + $0 } }
}

import Foundation

func run() throws {
    let args = CommandLine.arguments
    guard args.count == 4 else { throw CheckError.usage }
    let library = URL(fileURLWithPath: args[1])
    let inputs = URL(fileURLWithPath: args[2])
    let engines = try Engines(library: library, inputs: inputs)
    if args[3] == "check" {
        try check(engines, library: library)
    } else if let rounds = Int(args[3]), (1...1000).contains(rounds) {
        try measure(engines, inputs: inputs, rounds: rounds)
    } else {
        throw CheckError.usage
    }
}

do {
    try run()
} catch {
    FileHandle.standardError.write(Data("Comparison aborted. \(error)\n".utf8))
    exit(1)
}

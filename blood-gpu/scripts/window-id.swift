import CoreGraphics

// The number of the largest window of a process that is on screen.
let pid = Int(CommandLine.arguments[1])!
let all = CGWindowListCopyWindowInfo([.optionOnScreenOnly], kCGNullWindowID) as! [[String: Any]]
func area(_ w: [String: Any]) -> Double {
    let b = w["kCGWindowBounds"] as! [String: Double]
    return b["Width"]! * b["Height"]!
}
let mine = all.filter { $0["kCGWindowOwnerPID"] as? Int == pid }
print(mine.max { area($0) < area($1) }?["kCGWindowNumber"] as? Int ?? 0)

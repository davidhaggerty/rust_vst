#!/usr/bin/env swift
// Resolve the on-screen window ID (CGWindowID) for a window whose title matches
// the given substring. Used by scripts/screenshot.sh to feed `screencapture -l<wid>`.
//
// Usage: find_window.swift "<title-substring>"
// Prints the numeric window id (kCGWindowNumber) to stdout, or nothing if not found.

import Cocoa

guard CommandLine.arguments.count >= 2 else {
    FileHandle.standardError.write("usage: find_window.swift <title-substring>\n".data(using: .utf8)!)
    exit(2)
}
let needle = CommandLine.arguments[1]

guard let info = CGWindowListCopyWindowInfo([.optionOnScreenOnly], kCGNullWindowID) as? [[String: Any]] else {
    exit(1)
}

for w in info {
    // Only consider windows with a non-zero layer (normal app windows) and a title.
    guard let layer = w[kCGWindowLayer as String] as? Int, layer == 0 else { continue }
    guard let title = w[kCGWindowName as String] as? String, !title.isEmpty else { continue }
    if title.contains(needle) {
        if let wid = w[kCGWindowNumber as String] as? Int {
            print(wid)
            exit(0)
        }
    }
}
exit(1)

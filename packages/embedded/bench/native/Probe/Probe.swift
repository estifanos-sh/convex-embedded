import Combine
import ConvexEmbedded
import Darwin
import Observation
import OSLog
import SwiftUI
import UIKit

/// The host comparison's Swift side (`packages/embedded/bench/native/diagnose.ts ios --hosts`),
/// launched with `-step hosts`: the bench's application's workloads, timed from process start.
@main
struct ProbeApp: App {
  var body: some Scene {
    WindowGroup {
      Text("hosts").task { await HostsRun(launched: Self.launched).run() }
    }
  }

  /// When this process started, in milliseconds on the host clock the simulator shares.
  private static var launched: Double {
    var info = kinfo_proc()
    var size = MemoryLayout<kinfo_proc>.stride
    var name: [Int32] = [CTL_KERN, KERN_PROC, KERN_PROC_PID, getpid()]
    sysctl(&name, 4, &info, &size, nil, 0)
    let start = info.kp_proc.p_starttime
    return Double(start.tv_sec) * 1000 + Double(start.tv_usec) / 1000
  }
}

@_silgen_name("cem_tally")
private func cemTally(_ out: UnsafeMutablePointer<UInt64>)

/// The host comparison's Swift side (`packages/embedded/bench/native/diagnose.ts ios --hosts`),
/// built over the bench's application (`PROBE_APP=bench`): the workloads, sizes and seed of
/// `packages/embedded/bench/native/hosts.ts`, each logged as the line it logs, on the main actor.
@MainActor
final class HostsRun {
  private static let mark = "convex-embedded-diagnostics"
  private static let letters = Array("abcdefghijklmnopqrstuvwxyz")
  private let seed = 20_260_924
  private let launched: Double
  private let log = Logger(subsystem: "dev.convex.embedded.probe", category: "hosts")
  private var at = 0

  init(launched: Double) {
    self.launched = launched
  }

  func run() async {
    let path = "hosts-\(Int(Date().timeIntervalSince1970 * 1000)).store"
    do {
      let started = Self.clock
      let before = Self.read()
      let client = ConvexClient(deploymentUrl: "", store: .open(path: path))
      try await first(client, 1)
      line("open", 1, before, [Self.clock - started], ["launchedUs": (Date().timeIntervalSince1970 * 1000 - launched) * 1000])
      let id: String = try await client.mutation("notes:create")
      try await measure("keystroke", 200) {
        try await client.mutation("notes:type", with: ["id": id, "text": self.letter()])
      }
      try await watched(client, id)
      let list: String = try await client.mutation("notes:create")
      var n = 0.0
      try await measure("append", 200) {
        try await client.mutation("notes:append", with: ["id": list, "n": n])
        n += 1
      }
      for card in 0..<50 {
        var args: [String: ConvexEncodable?] = ["n": Double(card)]
        if card % 2 == 0 { args["note"] = "note \(card)" }
        try await client.mutation("cards:seed", with: args)
      }
      try await measure("page", 100) { try await self.first(client, 50) }
      try await client.close()
    } catch {
      log.notice("\(Self.mark, privacy: .public) error \(Self.json(["workload": "hosts", "detail": String(describing: error)]), privacy: .public)")
    }
    let support = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
    try? FileManager.default.removeItem(at: support.appendingPathComponent("convex-embedded/\(path)"))
    log.notice("\(Self.mark, privacy: .public) done")
  }

  private func letter() -> String {
    defer { at += 1 }
    return String(Self.letters[(seed + at) % Self.letters.count])
  }

  /// `cards:page`'s first answer, its subscription then cancelled.
  private func first(_ client: ConvexClient, _ limit: Int) async throws {
    var held: AnyCancellable?
    try await withCheckedThrowingContinuation { (resume: CheckedContinuation<Void, Error>) in
      var pending: CheckedContinuation<Void, Error>? = resume
      held = client.subscribe(to: "cards:page", with: ["limit": Double(limit)], yielding: [Card].self)
        .sink(
          receiveCompletion: { completion in
            if case .failure(let error) = completion { pending?.resume(throwing: error) }
            pending = nil
          },
          receiveValue: { _ in
            pending?.resume()
            pending = nil
          })
    }
    held?.cancel()
  }

  /// Each keystroke timed from its call to the subscription's value holding it reaching the main
  /// thread.
  private func watched(_ client: ConvexClient, _ id: String) async throws {
    let watch = Watch()
    let held = client.subscribe(to: "notes:text", with: ["id": id], yielding: String?.self)
      .sink(receiveCompletion: { _ in }) { watch.land($0 ?? "") }
    defer { held.cancel() }
    await watch.until(nil)
    try await measure("watched", 100) {
      let typed = self.letter()
      let next = (watch.text ?? "") + typed
      let answered = Task { @MainActor in await watch.until(next) }
      try await client.mutation("notes:type", with: ["id": id, "text": typed])
      await answered.value
    }
  }

  /// The watched note's text and the one wait on it.
  private final class Watch {
    var text: String?
    private var wanted: (String?, CheckedContinuation<Void, Never>)?

    func land(_ value: String) {
      text = value
      guard let (want, resume) = wanted, want == nil || want == value else { return }
      wanted = nil
      resume.resume()
    }

    func until(_ want: String?) async {
      if let text, want == nil || want == text { return }
      await withCheckedContinuation { wanted = (want, $0) }
    }
  }

  private func measure(_ workload: String, _ ops: Int, _ op: () async throws -> Void) async throws {
    var samples: [Double] = []
    let before = Self.read()
    for _ in 0..<ops {
      let started = Self.clock
      try await op()
      samples.append(Self.clock - started)
    }
    line(workload, ops, before, samples)
  }

  private func line(_ workload: String, _ ops: Int, _ before: Read, _ samples: [Double], _ extra: [String: Double] = [:]) {
    let after = Self.read()
    let sorted = samples.sorted()
    let quantile = { (q: Double) in sorted[min(sorted.count - 1, Int(q * Double(sorted.count)))] }
    var fields: [String: Any] = [
      "hosts": true, "host": "swift", "seed": seed, "workload": workload, "ops": ops,
      "calls": after.tally[0] - before.tally[0], "gives": after.tally[1] - before.tally[1],
      "turns": after.tally[2] - before.tally[2], "bytesIn": after.tally[3] - before.tally[3],
      "bytesOut": after.tally[4] - before.tally[4], "coreNs": after.tally[5] - before.tally[5],
      "processNs": after.tally[6] - before.tally[6], "threadNs": after.tally[7] - before.tally[7],
      "medianUs": quantile(0.5), "p90Us": quantile(0.9),
      "memory": ["current": after.current, "peak": after.peak],
    ]
    for (key, value) in extra { fields[key] = value }
    log.notice("\(Self.mark, privacy: .public) \(Self.json(fields), privacy: .public)")
  }

  private struct Read {
    let tally: [Int64]
    let current: Double
    let peak: Double
  }

  private struct Card: Decodable {}

  /// The counts, the main thread's CPU time last among them, and the process's footprint.
  private static func read() -> Read {
    var counts = [UInt64](repeating: 0, count: 8)
    counts.withUnsafeMutableBufferPointer { cemTally($0.baseAddress.unsafelyUnwrapped) }
    var info = task_vm_info_data_t()
    var count = mach_msg_type_number_t(MemoryLayout<task_vm_info_data_t>.size / MemoryLayout<integer_t>.size)
    _ = withUnsafeMutablePointer(to: &info) {
      $0.withMemoryRebound(to: integer_t.self, capacity: Int(count)) {
        task_info(mach_task_self_, task_flavor_t(TASK_VM_INFO), $0, &count)
      }
    }
    return Read(
      tally: counts.map { Int64(clamping: $0) }, current: Double(info.phys_footprint),
      peak: Double(info.ledger_phys_footprint_peak))
  }

  /// Microseconds on the monotonic clock.
  private static var clock: Double { Double(DispatchTime.now().uptimeNanoseconds) / 1000 }

  private static func json(_ value: Any) -> String {
    guard let data = try? JSONSerialization.data(withJSONObject: value, options: [.sortedKeys]) else { return "{}" }
    return String(decoding: data, as: UTF8.self)
  }
}

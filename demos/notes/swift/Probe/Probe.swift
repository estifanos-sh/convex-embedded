import Combine
import ConvexMobile
import Darwin
import Observation
import OSLog
import SwiftUI
import UIKit

/// Built over `packages/swift` (`EMBEDDED`) and over the official convex-swift, through the API both share.
@main
struct ProbeApp: App {
  @State private var probe = Probe()

  var body: some Scene {
    WindowGroup {
      List(probe.rows) { Text($0.title) }
        .task { await probe.run() }
    }
  }
}

struct Summary: Decodable, Identifiable, Equatable {
  let _id: String
  let title: String

  var id: String { _id }
}

struct Page: Decodable {
  let page: [Summary]
}

@MainActor @Observable
final class Probe {
  private(set) var rows: [Summary] = []
  @ObservationIgnored private let client: ConvexClient
  @ObservationIgnored private let step: String
  @ObservationIgnored private var held: [AnyCancellable] = []
  @ObservationIgnored private let log = Logger(subsystem: "dev.convex.embedded.probe", category: "probe")
  private var connected = false
  private var synced = false
  private var acked = 0
  private var remote = 0
  @ObservationIgnored private var refused = 0
  @ObservationIgnored private var linked = false

  init() {
    client = ConvexClient(deploymentUrl: UserDefaults.standard.string(forKey: "url") ?? "")
    step = UserDefaults.standard.string(forKey: "step") ?? "open"
    client.watchWebSocketState()
      .receive(on: DispatchQueue.main)
      .sink { [weak self] state in
        guard let self else { return }
        if state == .connected, !self.linked {
          self.linked = true
          self.mark("connected", self.now - self.launched)
        }
        self.connected = state == .connected
      }
      .store(in: &held)
    #if EMBEDDED
      client.watchConnectionState()
        .receive(on: DispatchQueue.main)
        .sink { [weak self] state in
          self?.synced = state.isWebSocketConnected && state.inflightMutations == 0
        }
        .store(in: &held)
    #endif
  }

  func run() async {
    mark("start", now - launched)
    if step == "late" { await backgrounded() }
    let page: Page = await first(
      "documents:list", ["paginationOpts": ["numItems": 32.0, "cursor": nil] as [String: ConvexEncodable?]]
    ) { [weak self] in self?.rows = $0.page }
    mark("page", now - launched, "rows=\(page.page.count) launched=\(launched)")
    if step == "write" {
      await write()
    } else if step == "remote", let target = page.page.first {
      await follow(target.id)
    } else if step == "drain" {
      await drain()
    }
    footprint()
  }

  private func write() async {
    let started = now
    do {
      let _: Summary = try await client.mutation("documents:write", with: ["title": "probe write"])
    } catch {
      return mark("failed", 0, String(describing: error))
    }
    mark("write-return", now - started)
    await acknowledged()
    mark("write-acked", now - started)
  }

  /// A remote title is `remote <ms>` on the host clock the simulator shares.
  private func follow(_ id: String) async {
    let ready = now
    watch("documents:read", ["id": id], [Summary].self) { [weak self] rows in
      guard let self, let title = rows.first?.title, title.hasPrefix("remote "),
        let stamp = Double(title.dropFirst("remote ".count)), stamp + 1 > ready
      else { return }
      self.remote += 1
      self.mark("remote", self.now - stamp, "n=\(self.remote) at=\(self.now) stamp=\(stamp)")
    }
    mark("remote-ready", 0, id)
    await until { self.remote >= 10 }
  }

  private func drain() async {
    await until { self.connected }
    mark("drain-ready", now)
    await until { !self.connected }
    let started = now
    for index in 0..<200 {
      Task {
        do {
          let _: Summary = try await client.mutation("documents:write", with: ["title": "queued \(index)"])
        } catch {
          self.refused += 1
        }
        self.acked += 1
      }
    }
    #if EMBEDDED
      await until { self.acked == 200 }
    #endif
    mark("drain-queued", now - started)
    await until { self.connected }
    let connected = now
    mark("drain-connected", connected)
    await acknowledged()
    mark("drain-acked", now, "after=\(now - connected) refused=\(refused)")
  }

  /// The application entered the background, so the store opens there with no background edge
  /// after it, as after a background launch.
  private func backgrounded() async {
    await withCheckedContinuation { (resume: CheckedContinuation<Void, Never>) in
      var pending: CheckedContinuation<Void, Never>? = resume
      NotificationCenter.default.publisher(for: UIApplication.didEnterBackgroundNotification)
        .receive(on: DispatchQueue.main)
        .sink { _ in
          pending?.resume()
          pending = nil
        }
        .store(in: &held)
      mark("late-ready", 0)
    }
  }

  private func acknowledged() async {
    #if EMBEDDED
      await until { self.synced }
    #else
      await until { self.acked == 200 || self.step != "drain" }
    #endif
  }

  private func first<T: Decodable>(
    _ name: String, _ args: [String: ConvexEncodable?], _ each: @escaping (T) -> Void
  ) async -> T {
    await withCheckedContinuation { (resume: CheckedContinuation<T, Never>) in
      var pending: CheckedContinuation<T, Never>? = resume
      watch(name, args, T.self) { value in
        each(value)
        pending?.resume(returning: value)
        pending = nil
      }
    }
  }

  private func watch<T: Decodable>(
    _ name: String, _ args: [String: ConvexEncodable?], _ type: T.Type, _ each: @escaping (T) -> Void
  ) {
    client.subscribe(to: name, with: args, yielding: T.self)
      .receive(on: DispatchQueue.main)
      .sink(
        receiveCompletion: { [weak self] completion in
          guard case .failure(let error) = completion else { return }
          self?.mark("failed", 0, String(describing: error))
        },
        receiveValue: each
      )
      .store(in: &held)
  }

  private var now: Double { Date().timeIntervalSince1970 * 1000 }

  private var launched: Double {
    var info = kinfo_proc()
    var size = MemoryLayout<kinfo_proc>.stride
    var name: [Int32] = [CTL_KERN, KERN_PROC, KERN_PROC_PID, getpid()]
    sysctl(&name, 4, &info, &size, nil, 0)
    let start = info.kp_proc.p_starttime
    return Double(start.tv_sec) * 1000 + Double(start.tv_usec) / 1000
  }

  private func mark(_ name: String, _ ms: Double, _ detail: String = "") {
    log.notice(
      "probe \(name, privacy: .public) \(ms, format: .fixed(precision: 2), privacy: .public) \(detail, privacy: .public)"
    )
  }

  private func footprint() {
    var info = task_vm_info_data_t()
    var count = mach_msg_type_number_t(MemoryLayout<task_vm_info_data_t>.size / MemoryLayout<integer_t>.size)
    let read = withUnsafeMutablePointer(to: &info) {
      $0.withMemoryRebound(to: integer_t.self, capacity: Int(count)) {
        task_info(mach_task_self_, task_flavor_t(TASK_VM_INFO), $0, &count)
      }
    }
    guard read == KERN_SUCCESS else { return }
    mark("footprint", Double(info.phys_footprint), "peak=\(info.ledger_phys_footprint_peak)")
  }

  private func until(_ condition: @escaping @MainActor () -> Bool) async {
    while !condition() {
      await withCheckedContinuation { (resume: CheckedContinuation<Void, Never>) in
        var pending: CheckedContinuation<Void, Never>? = resume
        let held = withObservationTracking(condition) {
          DispatchQueue.main.async {
            pending?.resume()
            pending = nil
          }
        }
        if held {
          pending?.resume()
          pending = nil
        }
      }
    }
  }
}

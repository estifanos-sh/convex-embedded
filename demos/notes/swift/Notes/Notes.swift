import Combine
import ConvexMobile
import SwiftUI

struct Summary: Decodable, Identifiable {
  let _id: String
  let title: String
  @ConvexFloat var updatedAt: Double

  var id: String { _id }
}

struct Page: Decodable {
  let page: [Summary]
}

/// The notes list: one subscription to the first page of `documents:list`, and a button that
/// writes a note, online or not.
struct Notes: View {
  let client: ConvexClient
  @State private var page: [Summary]?
  @State private var failure: String?
  @State private var connected = false
  @State private var subscription: AnyCancellable?
  @State private var watching: AnyCancellable?

  var body: some View {
    NavigationStack {
      Group {
        if let page {
          List(page) { Text($0.title) }
        } else {
          ProgressView()
        }
      }
      .navigationTitle("Notes")
      .toolbar {
        ToolbarItem(placement: .status) {
          Text(connected ? "Connected" : "Connecting").font(.footnote)
        }
        ToolbarItem(placement: .primaryAction) {
          Button("New", systemImage: "square.and.pencil") { Task { await write() } }
        }
      }
      .safeAreaInset(edge: .bottom) {
        if let failure { Text(failure).font(.footnote).foregroundStyle(.red).padding() }
      }
    }
    .task {
      subscription = client.subscribe(
        to: "documents:list",
        with: ["paginationOpts": ["numItems": 50.0, "cursor": nil] as [String: ConvexEncodable?]],
        yielding: Page.self
      )
      .receive(on: DispatchQueue.main)
      .sink(
        receiveCompletion: { if case .failure(let error) = $0 { failure = error.localizedDescription } },
        receiveValue: { page = $0.page })
      watching = client.watchWebSocketState()
        .receive(on: DispatchQueue.main)
        .sink { connected = $0 == .connected }
    }
  }

  private func write() async {
    do {
      let _: Summary = try await client.mutation(
        "documents:write", with: ["title": "Note \(Date().formatted(date: .omitted, time: .standard))"])
    } catch {
      failure = error.localizedDescription
    }
  }
}

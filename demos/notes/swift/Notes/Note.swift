import SwiftUI

/// One document: its title and body edited in place, its likes, tags and review status, and its
/// revisions; loading until the device holds the row and every block of the body.
struct NoteScreen: View {
  @Bindable var note: NoteModel
  let app: AppModel
  @State private var deleting = false
  @FocusState private var focus: Field?

  private enum Field { case title, body }

  var body: some View {
    ZStack {
      Theme.surface.ignoresSafeArea()
      if let reason = note.unavailable {
        Placeholder(
          title: "Document unavailable", message: reason, error: true,
          action: ("Open again", note.reopen))
        .transition(.opacity)
      } else if note.loaded {
        editor.transition(.opacity)
      } else {
        VStack(spacing: 12) {
          ProgressView().tint(Theme.accent)
          Text("Opening").font(.system(size: 15)).foregroundStyle(Theme.secondary)
        }
        .transition(.opacity)
      }
    }
    .animation(.smooth, value: note.loaded)
    .animation(.smooth, value: note.unavailable)
    .navigationBarTitleDisplayMode(.inline)
    .toolbarBackground(Theme.surface, for: .navigationBar)
    .toolbar {
      ToolbarItem(placement: .principal) {
        StatusPill(
          link: app.connection.link, saving: note.saving, failure: note.saveFailure,
          retry: {
            note.title.retry()
            note.body.retry()
          })
      }
      ToolbarItemGroup(placement: .topBarTrailing) {
        Button("Revisions", systemImage: "clock.arrow.circlepath") { note.revisionsShown = true }
          .disabled(!note.loaded)
        Menu("More", systemImage: "ellipsis.circle") {
          Button("Delete Document", systemImage: "trash", role: .destructive) { deleting = true }
        }
        .disabled(note.read.value?.isEmpty != false)
      }
      ToolbarItemGroup(placement: .keyboard) {
        Spacer()
        Button("Done") { focus = nil }
      }
    }
    .confirmationDialog(
      "Delete this document?", isPresented: $deleting, titleVisibility: .visible
    ) {
      Button("Delete Document", role: .destructive) { Task { await app.delete(note.id) } }
    } message: {
      Text("“\(note.title.draft.isEmpty ? "Untitled" : note.title.draft)” will be removed from every device.")
    }
    .sheet(isPresented: $note.revisionsShown, onDismiss: note.closeRevisions) {
      RevisionsSheet(note: note)
    }
  }

  private var editor: some View {
    VStack(alignment: .leading, spacing: 0) {
      TextField(
        "Untitled", text: Binding(get: { note.title.draft }, set: { note.type($0) }), axis: .vertical
      )
      .font(.system(size: 28, weight: .bold))
      .foregroundStyle(Theme.primary)
      .focused($focus, equals: .title)
      .submitLabel(.next)
      .onSubmit { focus = .body }
      .padding(.horizontal, 20)
      .padding(.top, 8)
      .accessibilityLabel("Document title")
      MetaBar(note: note)
        .padding(.horizontal, 20)
        .padding(.vertical, 12)
      if let failure = note.saveFailure ?? note.failure {
        Banner(message: failure) { note.failure = nil }
          .padding(.horizontal, 16)
          .padding(.bottom, 8)
      }
      Divider().overlay(Theme.border)
      TextEditor(text: Binding(get: { note.body.text }, set: { note.body.edit($0) }))
        .font(.system(size: 17))
        .lineSpacing(4)
        .foregroundStyle(Theme.primary)
        .scrollContentBackground(.hidden)
        .focused($focus, equals: .body)
        .padding(.horizontal, 15)
        .overlay(alignment: .topLeading) {
          if note.body.text.isEmpty {
            Text("Start writing…")
              .font(.system(size: 17)).foregroundStyle(Theme.tertiary)
              .padding(.horizontal, 20).padding(.top, 8)
              .allowsHitTesting(false)
          }
        }
        .accessibilityLabel("Document body")
      VStack(alignment: .leading, spacing: 4) {
        if note.body.hidden > 0 {
          Text("\(note.body.hidden) more blocks (images, tables, nested lists) open on the web")
            .font(.system(size: 12)).foregroundStyle(Theme.tertiary)
        }
        PerfReadout(perf: app.perf, kinds: [.open, .keystroke])
      }
      .padding(.horizontal, 20).padding(.vertical, 8)
    }
  }
}

/// Likes, tags and review status. Likes and tags are collaborative values written as plain ones,
/// so every device's likes add up and tags merge.
private struct MetaBar: View {
  let note: NoteModel
  @State private var tag = ""

  var body: some View {
    let meta = note.meta.value ?? nil
    ScrollView(.horizontal, showsIndicators: false) {
      HStack(spacing: 8) {
        Button {
          Task { await note.like() }
        } label: {
          Label(meta.map { "\(Int($0.likes))" } ?? "–", systemImage: "heart.fill")
            .font(.system(size: 13, weight: .semibold))
            .foregroundStyle(Theme.primary)
            .padding(.horizontal, 10).frame(height: 30)
            .background(Theme.raised, in: Capsule())
        }
        .buttonStyle(.plain)
        .disabled(meta == nil)
        .sensoryFeedback(.increase, trigger: meta?.likes)
        .accessibilityLabel("Like document")
        if let review = note.review.value ?? nil {
          Label(review.status.capitalized, systemImage: "checkmark.seal")
            .font(.system(size: 13)).foregroundStyle(Theme.secondary)
            .padding(.horizontal, 10).frame(height: 30)
            .overlay(Capsule().stroke(Theme.border))
            .accessibilityLabel("Review status \(review.status)")
            .transition(.blurReplace)
        }
        ForEach(meta?.tags ?? [], id: \.self) { held in
          HStack(spacing: 4) {
            Text("#\(held)")
            Button("Remove tag \(held)", systemImage: "xmark") {
              Task { await note.tag(held, present: false) }
            }
            .labelStyle(.iconOnly)
            .font(.system(size: 10, weight: .bold))
          }
          .font(.system(size: 13)).foregroundStyle(Theme.secondary)
          .padding(.horizontal, 10).frame(height: 30)
          .background(Theme.background, in: Capsule())
        }
        TextField("Add tag", text: $tag)
          .font(.system(size: 13))
          .textInputAutocapitalization(.never)
          .autocorrectionDisabled()
          .submitLabel(.done)
          .frame(width: 90)
          .disabled(meta == nil)
          .onSubmit {
            let held = tag.trimmingCharacters(in: .whitespaces)
            tag = ""
            if !held.isEmpty { Task { await note.tag(held, present: true) } }
          }
      }
      .animation(.smooth, value: note.review.value)
      .animation(.smooth, value: meta?.tags)
    }
  }
}

/// A document's revisions: the writes the deployment refused, kept rather than lost, and the
/// savepoints taken; restoring one writes it back as an ordinary replicated mutation.
private struct RevisionsSheet: View {
  let note: NoteModel
  @Environment(\.dismiss) private var dismiss
  @State private var busy = false

  var body: some View {
    NavigationStack {
      Group {
        switch note.revisions?.state ?? .loading {
        case .loading:
          ProgressView().tint(Theme.accent).frame(maxWidth: .infinity, maxHeight: .infinity)
        case .failed(let message):
          Placeholder(title: "Couldn’t read revisions", message: message, error: true)
        case .ready(let page):
          list(page.page.filter { $0.status == "retained" }.sorted { $0.createdAt > $1.createdAt })
        }
      }
      .background(Theme.background)
      .navigationTitle("Revisions")
      .navigationBarTitleDisplayMode(.inline)
      .toolbar {
        ToolbarItem(placement: .cancellationAction) { Button("Done") { dismiss() } }
        ToolbarItem(placement: .primaryAction) {
          Button("Savepoint", systemImage: "square.and.arrow.down") {
            Task {
              busy = true
              await note.savepoint()
              busy = false
            }
          }
          .disabled(busy)
        }
      }
      .navigationDestination(for: NoteModel.Revision.self) { RevisionDetail(note: note, revision: $0) }
    }
    .presentationDetents([.medium, .large])
    .onAppear(perform: note.openRevisions)
  }

  @ViewBuilder private func list(_ revisions: [NoteModel.Revision]) -> some View {
    if revisions.isEmpty {
      Placeholder(
        title: "No revisions yet",
        message: "A write the app refused is kept here instead of being lost. Take a savepoint to come back to.")
    } else {
      List {
        ForEach(Self.sections, id: \.0) { kind, title in
          let entries = revisions.filter { Self.section($0.origin) == kind }
          if !entries.isEmpty {
            Section(title) {
              ForEach(entries) { revision in
                NavigationLink(value: revision) {
                  Label {
                    VStack(alignment: .leading, spacing: 2) {
                      Text(Self.origin(revision.origin)).font(.system(size: 15, weight: .semibold))
                      Text(Date(timeIntervalSince1970: revision.createdAt / 1000), format: Self.time)
                        .font(.system(size: 12)).foregroundStyle(Theme.tertiary)
                    }
                  } icon: {
                    Image(systemName: revision.origin == "rejected" ? "nosign" : "bookmark")
                  }
                }
                .listRowBackground(Theme.surface)
              }
            }
          }
        }
      }
      .scrollContentBackground(.hidden)
    }
  }

  private static let sections = [
    ("rejected", "Rejected writes"), ("savepoint", "Savepoints"), ("other", "Earlier versions"),
  ]

  private static func section(_ origin: String) -> String {
    origin == "rejected" || origin == "savepoint" ? origin : "other"
  }

  static func origin(_ origin: String) -> String {
    switch origin {
    case "delete": "Deleted row"
    case "displaced": "Displaced version"
    case "rejected": "Rejected write"
    default: "Savepoint"
    }
  }

  static let time = Date.FormatStyle().month(.abbreviated).day().hour().minute().second()
}

extension NoteModel.Revision: Hashable {
  func hash(into hasher: inout Hasher) { hasher.combine(revId) }
}

private struct RevisionDetail: View {
  let note: NoteModel
  let revision: NoteModel.Revision
  @Environment(\.dismiss) private var dismiss
  @State private var busy = false

  var body: some View {
    List {
      Section(revision.deleted ? "A deletion" : "What this revision holds") {
        ForEach(["title", "status", "reviewer", "updatedAt"], id: \.self) { field in
          if let value = revision.value?[field] {
            LabeledContent(field, value: shown(field, value))
          }
        }
        if let code = revision.code { LabeledContent("refused", value: code) }
        if let data = revision.data { LabeledContent("why", value: data.shown) }
      }
      .listRowBackground(Theme.surface)
      if let failure = note.failure {
        Banner(message: failure) { note.failure = nil }.listRowBackground(Color.clear)
      }
    }
    .scrollContentBackground(.hidden)
    .background(Theme.background)
    .navigationTitle(RevisionsSheet.origin(revision.origin))
    .toolbar {
      Button("Restore", systemImage: "arrow.uturn.backward") {
        Task {
          busy = true
          await note.restore(revision.revId)
          busy = false
          if note.failure == nil { dismiss() }
        }
      }
      .disabled(busy)
    }
  }

  private func shown(_ field: String, _ value: JSON) -> String {
    if field == "updatedAt", let ms = value.number {
      return Date(timeIntervalSince1970: ms / 1000).formatted(RevisionsSheet.time)
    }
    return value.shown
  }
}

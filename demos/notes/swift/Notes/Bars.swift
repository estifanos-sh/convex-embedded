import SwiftUI

/// A kind of block a person can turn a block into, with the props BlockNote gives a new one.
struct Kind: Identifiable, Equatable {
  let id: String
  let title: String
  let symbol: String
  let type: String
  let props: [String: JSON]
  let words: [String]

  static let all: [Kind] = [
    Kind(id: "text", title: "Text", symbol: "textformat", type: "paragraph", props: Typeset.base, words: ["paragraph", "plain"]),
    heading(1, "textformat.size.larger"),
    heading(2, "textformat.size"),
    heading(3, "textformat.size.smaller"),
    Kind(id: "bullet", title: "Bulleted list", symbol: "list.bullet", type: "bulletListItem", props: Typeset.base, words: ["unordered", "ul", "-"]),
    Kind(
      id: "numbered", title: "Numbered list", symbol: "list.number", type: "numberedListItem", props: Typeset.base,
      words: ["ordered", "ol", "1."]),
    Kind(
      id: "todo", title: "To-do list", symbol: "checklist", type: "checkListItem",
      props: Typeset.base.merging(["checked": .bool(false)]) { $1 }, words: ["check", "task", "[]"]),
    Kind(
      id: "toggle", title: "Toggle list", symbol: "chevron.right.square", type: "toggleListItem", props: Typeset.base,
      words: ["collapse", "fold"]),
    Kind(
      id: "quote", title: "Quote", symbol: "text.quote", type: "quote",
      props: ["backgroundColor": .string("default"), "textColor": .string("default")], words: ["blockquote", ">"]),
    Kind(
      id: "code", title: "Code", symbol: "chevron.left.forwardslash.chevron.right", type: "codeBlock",
      props: ["language": .string("text")], words: ["snippet", "```"]),
    Kind(id: "divider", title: "Divider", symbol: "minus", type: "divider", props: [:], words: ["rule", "line", "hr", "---"]),
    Kind(id: "callout", title: "Callout", symbol: "lightbulb", type: "callout", props: Typeset.base, words: ["note", "info", "tip"]),
  ]

  /// A slash command's photo-library pick: an `image` block placed after the block, not a turn.
  static let image = Kind(id: "image", title: "Image", symbol: "photo", type: "image", props: [:], words: ["photo", "picture", "img"])

  private static func heading(_ level: Int, _ symbol: String) -> Kind {
    Kind(
      id: "h\(level)", title: "Heading \(level)", symbol: symbol, type: "heading",
      props: Typeset.base.merging(["level": .number(Double(level))]) { $1 }, words: ["title", "h\(level)", String(repeating: "#", count: level)])
  }

  /// The kind a block of `type` with `props` is.
  static func of(_ type: String, _ props: [String: JSON]) -> Kind {
    if type == "heading" {
      let level = Int(props["level"]?.number ?? 1)
      return all.first { $0.id == "h\(level)" } ?? all[1]
    }
    return all.first { $0.type == type } ?? all[0]
  }

  /// The kinds a slash command's words name, best first.
  static func matching(_ query: String) -> [Kind] {
    let words = query.lowercased()
    let all = all + [image]
    guard !words.isEmpty else { return all }
    let starts = all.filter { $0.title.lowercased().hasPrefix(words) || $0.id.hasPrefix(words) }
    let rest = all.filter { kind in
      !starts.contains(kind)
        && (kind.title.lowercased().contains(words) || kind.words.contains { $0.hasPrefix(words) })
    }
    return starts + rest
  }

  /// This kind's props, keeping the colors and alignment the block had.
  func props(keeping old: [String: JSON]) -> [String: JSON] {
    var props = self.props
    for key in ["backgroundColor", "textColor", "textAlignment"] where props[key] != nil {
      if let value = old[key] { props[key] = value }
    }
    return props
  }

  var text: Bool { type != "divider" }
}

/// What the formatting bar shows: the marks over the selection, the block's kind, and what a tap does.
@MainActor @Observable
final class Formatting {
  enum Act {
    case mark(String)
    case link
    case turn(Kind)
    case indent
    case outdent
    case select
    case done
  }

  var marks: Set<String> = []
  var kind = Kind.all[0]
  @ObservationIgnored var act: (Act) -> Void = { _ in }
}

/// The formatting bar above the keyboard: the block's kind, the marks, nesting and selecting blocks.
@available(iOS 26.0, *)
struct FormatBar: View {
  let state: Formatting

  var body: some View {
    GlassEffectContainer(spacing: 8) {
      HStack(spacing: 8) {
        ScrollView(.horizontal, showsIndicators: false) {
          HStack(spacing: 2) {
            Menu {
              ForEach(Kind.all) { kind in
                Button(kind.title, systemImage: kind.symbol) { state.act(.turn(kind)) }
              }
            } label: {
              HStack(spacing: 4) {
                Image(systemName: state.kind.symbol)
                Image(systemName: "chevron.up.chevron.down").font(.figtree(10, .semibold))
              }
              .frame(height: 40).padding(.horizontal, 10)
            }
            .accessibilityLabel("Turn into")
            Divider().frame(height: 22)
            mark("bold", "bold", "Bold")
            mark("italic", "italic", "Italic")
            mark("underline", "underline", "Underline")
            mark("strike", "strikethrough", "Strikethrough")
            mark("code", "chevron.left.forwardslash.chevron.right", "Code")
            button("link", "Link", active: state.marks.contains("link")) { state.act(.link) }
            Divider().frame(height: 22)
            button("decrease.indent", "Outdent") { state.act(.outdent) }
            button("increase.indent", "Indent") { state.act(.indent) }
            button("checkmark.circle", "Select blocks") { state.act(.select) }
          }
          .padding(.horizontal, 6)
        }
        .clipShape(.capsule)
        .glassEffect(.regular.interactive(), in: .capsule)
        Button {
          state.act(.done)
        } label: {
          Image(systemName: "keyboard.chevron.compact.down").frame(width: 44, height: 44)
        }
        .glassEffect(.regular.interactive(), in: .circle)
        .accessibilityLabel("Hide keyboard")
      }
      .padding(.horizontal, 12)
      .padding(.vertical, 4)
    }
    .tint(.primary)
    .foregroundStyle(.primary)
  }

  private func mark(_ key: String, _ symbol: String, _ label: String) -> some View {
    button(symbol, label, active: state.marks.contains(key)) { state.act(.mark(key)) }
  }

  private func button(_ symbol: String, _ label: String, active: Bool = false, _ action: @escaping () -> Void)
    -> some View
  {
    Button(action: action) {
      Image(systemName: symbol)
        .font(.figtree(Theme.sizeText, active ? .bold : .regular))
        .frame(width: 38, height: 40)
        .background(active ? Theme.backgroundSelected : .clear, in: .rect(cornerRadius: Theme.radiusSmall))
    }
    .accessibilityLabel(label)
    .accessibilityAddTraits(active ? .isSelected : [])
  }
}

/// The slash command's kinds, filtered by the words typed after the slash.
@MainActor @Observable
final class Slash {
  var matches: [Kind] = []
  var highlighted = 0
  @ObservationIgnored var choose: (Kind) -> Void = { _ in }
}

@available(iOS 26.0, *)
struct SlashMenu: View {
  let state: Slash

  var body: some View {
    ScrollViewReader { reader in
      ScrollView {
        VStack(alignment: .leading, spacing: 2) {
          Text("Turn into")
            .font(.figtree(Theme.sizeCaption, .semibold)).foregroundStyle(.secondary)
            .padding(.horizontal, 12).padding(.top, 10).padding(.bottom, 2)
          ForEach(Array(state.matches.enumerated()), id: \.element.id) { index, kind in
            Button {
              state.choose(kind)
            } label: {
              HStack(spacing: 12) {
                Image(systemName: kind.symbol)
                  .font(.figtree(Theme.sizeBody, .medium))
                  .frame(width: 32, height: 32)
                  .background(.quaternary, in: .rect(cornerRadius: Theme.radiusSmall))
                Text(kind.title).font(.figtree(Theme.sizeText))
                Spacer()
              }
              .padding(.horizontal, 8).padding(.vertical, 4)
              .background(
                index == state.highlighted ? Theme.backgroundSelected : .clear, in: .rect(cornerRadius: Theme.radiusSmall)
              )
              .contentShape(.rect)
            }
            .buttonStyle(.plain)
            .id(kind.id)
          }
        }
        .padding(6)
      }
      .onChange(of: state.highlighted) { _, index in
        if state.matches.indices.contains(index) { reader.scrollTo(state.matches[index].id) }
      }
    }
    .frame(width: 260)
    .frame(maxHeight: 300)
    .glassEffect(.regular, in: .rect(cornerRadius: 22))
  }
}

/// What a selection of blocks can do.
@MainActor @Observable
final class Picking {
  enum Act {
    case copy
    case cut
    case paste
    case delete
    case turn(Kind)
    case done
  }

  var count = 0
  @ObservationIgnored var act: (Act) -> Void = { _ in }
}

@available(iOS 26.0, *)
struct SelectionBar: View {
  let state: Picking

  var body: some View {
    GlassEffectContainer(spacing: 10) {
      HStack(spacing: 10) {
        HStack(spacing: 2) {
          Text(state.count == 1 ? "1 block" : "\(state.count) blocks")
            .font(.figtree(Theme.sizeBody, .semibold)).padding(.horizontal, 12)
            .contentTransition(.numericText())
          Menu {
            ForEach(Kind.all.filter(\.text)) { kind in
              Button(kind.title, systemImage: kind.symbol) { state.act(.turn(kind)) }
            }
          } label: {
            Image(systemName: "arrow.triangle.2.circlepath").frame(width: 40, height: 44)
          }
          .accessibilityLabel("Turn into")
          item("doc.on.doc", "Copy", .copy)
          item("scissors", "Cut", .cut)
          item("doc.on.clipboard", "Paste", .paste)
          item("trash", "Delete", .delete).foregroundStyle(.red)
        }
        .padding(.horizontal, 4)
        .glassEffect(.regular.interactive(), in: .capsule)
        .disabled(state.count == 0)
        Button {
          state.act(.done)
        } label: {
          Image(systemName: "checkmark").font(.figtree(Theme.sizeHeadline, .semibold)).frame(width: 48, height: 48)
        }
        .glassEffect(.regular.tint(.blue).interactive(), in: .circle)
        .accessibilityLabel("Done selecting")
      }
    }
    .tint(.primary)
  }

  private func item(_ symbol: String, _ label: String, _ act: Picking.Act) -> some View {
    Button {
      state.act(act)
    } label: {
      Image(systemName: symbol).frame(width: 40, height: 44)
    }
    .accessibilityLabel(label)
  }
}

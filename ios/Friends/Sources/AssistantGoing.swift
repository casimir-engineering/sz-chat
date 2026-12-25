import Foundation

/// One message of a conversation, with what goes along of it.
struct GoingTurn {
    let turn: AssistantTurn
    let pictures: [Data]
    var files: [Attachment]
    /// Its pictures don't go along any more.
    var away: Bool

    var size: Int { turn.size + (away ? 0 : pictures.count * 6000) }
    /// Without its pictures and files, which it only shows.
    var left: GoingTurn { GoingTurn(turn:turn,pictures:pictures,files:files.map(\.left),away:away || !pictures.isEmpty) }
}

struct Going {
    let messages: [JSON]
    /// Those that go to the model as PDFs.
    var pdfs = [Attachment]()
    /// What there was no room for, by turn. It won't fit later either. Empty while the model isn't known: then there may be more room next time.
    var left = [GoingTurn]()
}

extension Array where Element == GoingTurn {
    /// The newest that fit, starting with a question.
    func newest(_ bytes: Int) -> [GoingTurn] {
        var left = bytes
        return [GoingTurn](reversed().prefix { left -= $0.size; return left >= 0 }.reversed().drop { !$0.turn.outgoing })
    }

    /// The newest that a model has room for, with as many of their files and pictures. Those of the newest messages come first.
    @MainActor func going(_ takes: ModelTakes) -> [GoingTurn] {
        var room = FileRoom(takes), pictures = FileLimits.pictures, full = false
        let talk = newest(room.talk)
        var going = [GoingTurn]((talk.isEmpty ? suffix(1) : talk[...]).reversed().map { one -> GoingTurn in
            guard !one.files.isEmpty || !one.pictures.isEmpty else { return one }
            if !one.away { pictures -= one.pictures.count }
            var next = one
            next.away = one.away || !one.pictures.isEmpty && (full || pictures < 0)
            if !full, !room.fit(FileShare.of(one.files,takes)) { full = true }
            if full { next.files = one.files.map(\.left) }
            return next
        }.reversed())
        func size(_ one: GoingTurn) -> Int { one.size + FileShare.of(one.files,takes).reduce(0) { $0 + $1.size } }
        var total = going.reduce(0) { $0 + size($1) }
        // What is oldest goes first, always with its answer. The question itself stays.
        while total > room.all, let next = going.indices.dropFirst().first(where:{ going[$0].turn.outgoing }) {
            total -= going[..<next].reduce(0) { $0 + size($1) }
            going.removeSubrange(..<next)
        }
        return going
    }

    /// As the model gets them.
    @MainActor func encoded(_ takes: ModelTakes) async -> [JSON] {
        let rows = map { one in (one.turn,one.away || takes.pictures == false ? [] : one.pictures,FileShare.of(one.files,takes).map(\.parts)) }
        let last = lastIndex { !$0.files.isEmpty }
        return await Task.detached(priority:.userInitiated) {
            rows.enumerated().map { index,row in
                var parts = row.2.flatMap { $0() }
                // Most models keep what comes again and again for a while by themselves, which costs less. Those of Anthropic want to be told how far.
                if index == last, takes.model.hasPrefix("anthropic/") {
                    parts.append(["type":"text","text":"(This was the last file.)","cache_control":["type":"ephemeral"]])
                }
                return row.0.message(row.1,parts)
            }
        }.value
    }

    /// What goes to the model, and what is let go of.
    @MainActor func sent(_ takes: ModelTakes) async -> Going {
        let going = going(takes)
        let pdfs = going.flatMap { one in zip(one.files,FileShare.of(one.files,takes)).filter { $0.1.pdf }.map(\.0) }
        let kept = Dictionary(uniqueKeysWithValues:going.map { ($0.turn.id,$0) })
        let left = takes.context == 0 ? [] : compactMap { one -> GoingTurn? in
            let now = kept[one.turn.id] ?? one.left
            return now.away != one.away || zip(now.files,one.files).contains { $0.0 !== $0.1 } ? now : nil
        }
        return Going(messages:await going.encoded(takes),pdfs:pdfs,left:left)
    }
}

extension RouterModels {
    /// What a model can take besides text.
    func takes(_ id: String) async -> ModelTakes {
        let sees = await sees(id), known = Self.known(id)
        return ModelTakes(model:id,pictures:sees,pdf:known?.reads,context:known?.context ?? 0)
    }
}

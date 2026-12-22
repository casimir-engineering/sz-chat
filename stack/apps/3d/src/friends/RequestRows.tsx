import { useState } from "react";
import type { ListRow } from "./protocol";
import { AvatarView, usePanel } from "./parts";
import { RowActionButton } from "./RowActionButton";

// Older helpers already supply incoming actions. Never infer a request from a name,
// translated label, a device-link request or matching discovery metadata.
export function isRequest(row: ListRow) {
  return (
    !row.blocked &&
    (row.request_direction === "outgoing" ||
      row.actions.some(
        (a) => a.action === "accept_request" || a.action === "decline_request",
      ))
  );
}

function RequestRow({
  row,
  onAccept,
}: {
  row: ListRow;
  onAccept: (id: string) => void;
}) {
  const panel = usePanel();
  const [busy, setBusy] = useState(false);
  const id = row.conversation_id;
  const pending = isRequest(row);
  const cancel =
    panel.store.strings.cancel_request ?? panel.store.strings.cancel;
  return (
    <li className="szf-row szf-nearby-request" aria-busy={busy}>
      <button
        type="button"
        className="szf-row-main"
        aria-label={row.accessibility_label}
        onClick={() => panel.openConversation(id)}
      >
        <AvatarView avatar={row.avatar} size={34} />
        <span className="szf-row-text">
          <span className="szf-row-title">{row.title}</span>
          {row.subtitle && (
            <span className="szf-row-subtitle">{row.subtitle}</span>
          )}
        </span>
      </button>
      {pending && (
        <span className="szf-row-actions">
          {row.request_direction === "outgoing"
            ? cancel && (
                <button
                  type="button"
                  disabled={busy}
                  className="szf-row-action worded"
                  onClick={async () => {
                    setBusy(true);
                    try {
                      panel.report(
                        await panel.store.send("cancel_request", {
                          conversation_id: id,
                        }),
                      );
                    } finally {
                      setBusy(false);
                    }
                  }}
                >
                  {cancel}
                </button>
              )
            : row.actions.map((action) => (
                <RowActionButton
                  key={action.action}
                  action={action}
                  pending={busy}
                  conversationId={id}
                  onResult={(ok) => {
                    setBusy(ok === null);
                    if (ok && action.action === "accept_request") onAccept(id);
                  }}
                />
              ))}
        </span>
      )}
    </li>
  );
}

export function RequestRows({
  pending,
  recent,
  onAccept,
}: {
  pending: ListRow[];
  recent: ListRow[];
  onAccept: (id: string) => void;
}) {
  const strings = usePanel().store.strings;
  function section(rows: ListRow[], label?: string) {
    if (!rows.length) return null;
    return (
      <section aria-label={label}>
        {label && (
          <div className="szf-people-header">
            <strong>{label}</strong>
          </div>
        )}
        <ul className="szf-rows" role="list">
          {rows.map((row) => (
            <RequestRow
              key={row.conversation_id}
              row={row}
              onAccept={onAccept}
            />
          ))}
        </ul>
      </section>
    );
  }
  return (
    <>
      {section(pending, strings.requests)}
      {section(recent, strings.recent_friends)}
    </>
  );
}

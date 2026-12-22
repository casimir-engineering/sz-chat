import type { RowAction } from "./protocol";
import { useArm, usePanel } from "./parts";
import { Glyph } from "./glyphs";

export function RowActionButton({
  action,
  conversationId,
  pending = false,
  onResult,
}: {
  action: RowAction;
  conversationId: string;
  pending?: boolean;
  onResult?: (ok: boolean | null) => void;
}) {
  const panel = usePanel();
  const arming = useArm(action.arm);
  const icon =
    action.icon === "accept"
      ? "check"
      : action.icon === "decline"
        ? "close"
        : action.icon === "block"
          ? "block"
          : null;
  if (
    !icon ||
    !["accept_request", "decline_request", "block"].includes(action.action)
  )
    return null;
  return (
    <button
      type="button"
      className={`szf-row-action ${action.icon} ${arming.armed ? "armed" : ""} ${
        !arming.armed && action.title ? "worded" : ""
      }`}
      title={arming.armed ? action.arm?.accessibility_label : action.label}
      aria-label={arming.armed ? action.arm?.accessibility_label : action.label}
      disabled={pending}
      onMouseLeave={arming.disarm}
      onClick={async (event) => {
        event.stopPropagation();
        if (!arming.click()) return;
        onResult?.(null);
        const reply = await panel.store.send(action.action, {
          conversation_id: conversationId,
        });
        panel.report(reply);
        onResult?.(reply.ok);
      }}
    >
      {arming.armed ? (
        action.arm?.label
      ) : action.title ? (
        action.title
      ) : (
        <Glyph name={icon} size={14} />
      )}
    </button>
  );
}

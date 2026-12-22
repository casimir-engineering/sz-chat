import { useRef, useState } from "react";
import { usePanel } from "./parts";

/** The Android host renders the exact public ID offline. Do not send a
 * profile link, identity material or private contact names to the encoder. */
export function IdQr({ value }: { value: string }) {
  const { bridge } = usePanel();
  const dialog = useRef<HTMLDialogElement>(null);
  const [image, setImage] = useState<string | null>(null);
  const pending = useRef(false);
  if (!bridge.qrImage || !value) return null;

  const show = async () => {
    const box = dialog.current;
    if (!box || !bridge.qrImage) return;
    if (!box.open) box.showModal();
    if (pending.current || image) return;
    pending.current = true;
    setImage(null);
    try {
      const png = await bridge.qrImage(value);
      setImage(png.startsWith("data:image/png;base64,") ? png : "");
    } catch {
      setImage("");
    } finally {
      pending.current = false;
    }
  };

  return (
    <>
      <button
        type="button"
        className="szf-button secondary szf-show-qr"
        aria-haspopup="dialog"
        onClick={show}
      >
        <svg
          aria-hidden="true"
          width="20"
          height="20"
          viewBox="0 0 20 20"
          fill="none"
          stroke="currentColor"
          strokeWidth="2"
        >
          <path d="M2 2h5v5H2zM13 2h5v5h-5zM2 13h5v5H2zM11 10v4h3v4h5M17 10v3h2M10 17v2" />
        </svg>
        Show QR
      </button>
      <dialog
        ref={dialog}
        className="szf-id-qr"
        aria-label="My Friends ID"
        onClick={(event) => {
          if (event.target === event.currentTarget) event.currentTarget.close();
        }}
        onKeyDown={(event) => {
          // A hardware keyboard can also trigger the underlying panel's Back.
          event.stopPropagation();
          if (
            event.key === "Escape" ||
            (event.key === "[" && (event.ctrlKey || event.metaKey))
          ) {
            event.preventDefault();
            event.currentTarget.close();
          }
        }}
      >
        <div className="szf-qr-card">
          <div className="szf-qr-image">
            {image ? (
              <img
                src={image}
                alt="Friends ID QR code"
                onError={() => setImage("")}
              />
            ) : image === "" ? (
              <div role="alert">
                <p>Couldn’t create the code.</p>
                <button
                  type="button"
                  className="szf-button link"
                  onClick={show}
                >
                  Retry
                </button>
              </div>
            ) : null}
          </div>
          <div className="szf-qr-details">
            <span>My Friends ID</span>
            <strong className="szf-id">{value}</strong>
            <button
              type="button"
              className="szf-button primary"
              onClick={() => dialog.current?.close()}
            >
              Done
            </button>
          </div>
        </div>
      </dialog>
    </>
  );
}

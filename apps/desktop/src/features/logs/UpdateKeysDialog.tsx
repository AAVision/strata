import { useState } from "react";
import { Loader2 } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogTitle } from "@/components/ui/dialog";
import { errorMessage } from "@/lib/api";
import { logsApi } from "@/lib/logsApi";
import { KeysInput } from "./KeysInput";

/** Replace the pasted keys of a source, e.g. when a temporary session token expires. */
export function UpdateKeysDialog({
  source,
  open,
  onOpenChange,
  onUpdated,
}: {
  source: string;
  open: boolean;
  onOpenChange: (o: boolean) => void;
  onUpdated: () => void;
}) {
  const [text, setText] = useState("");
  const [remember, setRemember] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  function close(o: boolean) {
    if (!o) {
      setText("");
      setError(null);
    }
    onOpenChange(o);
  }

  async function save() {
    setBusy(true);
    setError(null);
    try {
      await logsApi.setKeys(source, text, remember);
      close(false);
      onUpdated();
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(false);
    }
  }

  return (
    <Dialog open={open} onOpenChange={close}>
      <DialogContent>
        <DialogTitle className="text-base font-semibold">Update access keys · {source}</DialogTitle>
        <DialogDescription className="mb-3 text-xs text-muted-foreground">
          The old keys for this source are discarded (from memory and the keychain) and replaced.
        </DialogDescription>
        <KeysInput id="upd-keys" text={text} onText={setText} remember={remember} onRemember={setRemember} />
        {error && <p className="mt-2 rounded-md border border-bad/40 bg-bad/5 px-3 py-2 text-xs text-bad">{error}</p>}
        <div className="mt-4 flex justify-end gap-2">
          <Button variant="outline" onClick={() => close(false)}>
            Cancel
          </Button>
          <Button onClick={() => void save()} disabled={busy || !text.trim()}>
            {busy && <Loader2 className="animate-spin" />} Save keys
          </Button>
        </div>
      </DialogContent>
    </Dialog>
  );
}

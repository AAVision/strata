import { useEffect, useState } from "react";
import { Cloud, Loader2 } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Input, Label, inputClass } from "@/components/ui/input";
import { errorMessage } from "@/lib/api";
import { logsApi, type SourceView } from "@/lib/logsApi";

const REGIONS = [
  "us-east-1", "us-east-2", "us-west-1", "us-west-2", "eu-west-1", "eu-west-2", "eu-west-3", "eu-central-1",
  "eu-central-2", "eu-north-1", "eu-south-1", "me-south-1", "me-central-1", "il-central-1", "ap-south-1",
  "ap-southeast-1", "ap-southeast-2", "ap-northeast-1", "ap-northeast-2", "ca-central-1", "sa-east-1", "af-south-1",
];

/** Add a CloudWatch source: an AWS profile + region (+ optional role). No secrets are entered or stored. */
export function AddSourceForm({ onSaved }: { onSaved: (s: SourceView) => void }) {
  const [profiles, setProfiles] = useState<string[]>([]);
  const [name, setName] = useState("");
  const [profile, setProfile] = useState("");
  const [region, setRegion] = useState("eu-west-1");
  const [role, setRole] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    logsApi.profiles().then(setProfiles).catch(() => setProfiles([]));
  }, []);

  async function submit(e: React.FormEvent) {
    e.preventDefault();
    setBusy(true);
    setError(null);
    try {
      const s = await logsApi.saveSource({ name, profile: profile || null, region, role_arn: role || null });
      onSaved(s);
    } catch (err) {
      setError(errorMessage(err));
    } finally {
      setBusy(false);
    }
  }

  return (
    <form onSubmit={submit} className="space-y-4">
      <div className="grid grid-cols-2 gap-3">
        <div className="space-y-1.5">
          <Label htmlFor="src-name">Name</Label>
          <Input id="src-name" value={name} onChange={(e) => setName(e.target.value)} placeholder="prod-logs" maxLength={64} autoFocus />
        </div>
        <div className="space-y-1.5">
          <Label htmlFor="src-region">Region</Label>
          <Input id="src-region" list="aws-regions" value={region} onChange={(e) => setRegion(e.target.value)} spellCheck={false} />
          <datalist id="aws-regions">
            {REGIONS.map((r) => (
              <option key={r} value={r} />
            ))}
          </datalist>
        </div>
        <div className="space-y-1.5">
          <Label htmlFor="src-profile">AWS profile</Label>
          <select id="src-profile" className={inputClass} value={profile} onChange={(e) => setProfile(e.target.value)}>
            <option value="">Default credential chain</option>
            {profiles.map((p) => (
              <option key={p} value={p}>
                {p}
              </option>
            ))}
          </select>
          <p className="text-[11px] text-muted-foreground">
            From ~/.aws/config. For SSO profiles run <span className="font-mono">aws sso login</span> first.
          </p>
        </div>
        <div className="space-y-1.5">
          <Label htmlFor="src-role">Role ARN to assume (optional)</Label>
          <Input id="src-role" value={role} onChange={(e) => setRole(e.target.value)} placeholder="arn:aws:iam::123456789012:role/ReadLogs" spellCheck={false} />
        </div>
      </div>
      {error && <p className="rounded-md border border-bad/40 bg-bad/5 px-3 py-2 text-xs text-bad">{error}</p>}
      <div className="flex items-center justify-between gap-3">
        <p className="text-[11px] text-muted-foreground">
          StrataDB stores no AWS keys. It uses read-only calls only: DescribeLogGroups, FilterLogEvents, and Logs Insights
          when you ask (billed, with an estimate first).
        </p>
        <Button type="submit" disabled={busy || !name.trim() || !region.trim()}>
          {busy ? <Loader2 className="animate-spin" /> : <Cloud />} Save source
        </Button>
      </div>
    </form>
  );
}

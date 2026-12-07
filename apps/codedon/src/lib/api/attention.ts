/** Hand-written projection of `/v1/attention` (schema revision 37). */
export interface AttentionItemWire {
  id: string;
  source: "job" | "check" | "agent";
  severity: "needs-you" | "failure" | "warning";
  title: string;
  detail: string;
  at?: string;
  command: string;
  action: string;
}

export interface AttentionResponseWire {
  items: AttentionItemWire[];
}

export interface AttentionDismissResponseWire {
  id: string;
  dismissed: boolean;
}

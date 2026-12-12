import { memo } from "react";
import { Check, CheckCheck, FileDiff, Terminal, X } from "lucide-react";
import DiffView from "../../components/DiffView";
import type { PendingApproval } from "../../lib/types";

type ApprovalCardProps = {
  approval: PendingApproval;
  onResolve: (
    approval: PendingApproval,
    approved: boolean,
    allowForSession?: boolean
  ) => void;
};

const ApprovalCard = memo(function ApprovalCard({
  approval,
  onResolve,
}: ApprovalCardProps) {
  if (approval.kind === "command") {
    return (
      <div className="approval-card" role="region" aria-label="Command approval">
        <div className="approval-header">
          <Terminal size={14} />
          <strong>Approve shell command</strong>
          <span className="approval-meta">{approval.cwd}</span>
        </div>
        <pre className="approval-cmd">{approval.command}</pre>
        <div className="approval-actions">
          <button
            type="button"
            className="btn-approve"
            onClick={() => onResolve(approval, true, false)}
          >
            <Check size={13} />
            Allow
          </button>
          <button
            type="button"
            className="secondary-button"
            onClick={() => onResolve(approval, true, true)}
            title="Allow shell commands without prompting for the rest of this session"
          >
            <CheckCheck size={13} />
            Allow for session
          </button>
          <button
            type="button"
            className="btn-reject"
            onClick={() => onResolve(approval, false, false)}
          >
            <X size={13} />
            Deny
          </button>
        </div>
      </div>
    );
  }

  return (
    <div className="approval-card" role="region" aria-label="File change approval">
      <div className="approval-header">
        <FileDiff size={14} />
        <strong>
          {approval.operation === "write" ? "Create / Write" : "Edit"}{" "}
          {approval.path}
        </strong>
      </div>
      <div className="approval-diff-wrap">
        <DiffView diff={approval.diff} />
      </div>
      <div className="approval-actions">
        <button
          type="button"
          className="btn-approve"
          onClick={() => onResolve(approval, true, false)}
        >
          <Check size={13} />
          Apply
        </button>
        <button
          type="button"
          className="secondary-button"
          onClick={() => onResolve(approval, true, true)}
          title="Auto-apply file edits for the rest of this session"
        >
          <CheckCheck size={13} />
          Allow for session
        </button>
        <button
          type="button"
          className="btn-reject"
          onClick={() => onResolve(approval, false, false)}
        >
          <X size={13} />
          Reject
        </button>
      </div>
    </div>
  );
});

export default ApprovalCard;

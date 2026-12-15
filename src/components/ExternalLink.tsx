import type { AnchorHTMLAttributes, MouseEvent } from "react";
import { openExternal } from "../lib/api";

type ExternalLinkProps = Omit<AnchorHTMLAttributes<HTMLAnchorElement>, "href"> & { href: string };

export function ExternalLink({ href, children, onClick, ...props }: ExternalLinkProps) {
  async function handleClick(event: MouseEvent<HTMLAnchorElement>) {
    onClick?.(event);
    if (event.defaultPrevented) return;
    event.preventDefault();
    try {
      await openExternal(href);
    } catch {
      // The backend only opens allowlisted opencode.ai links; ignore failures.
    }
  }

  return (
    <a {...props} href={href} target="_blank" rel="noreferrer noopener" onClick={handleClick}>
      {children}
    </a>
  );
}

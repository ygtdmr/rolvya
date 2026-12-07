import {
  createContext,
  useContext,
  type AnchorHTMLAttributes,
  type ComponentType,
  type ReactNode,
} from "react";

export type AppLinkProps = Omit<
  AnchorHTMLAttributes<HTMLAnchorElement>,
  "href"
> & { to: string; children?: ReactNode };

function PlainLink({ to, ...rest }: AppLinkProps) {
  return <a href={to} {...rest} />;
}
const LinkContext = createContext<ComponentType<AppLinkProps>>(PlainLink);
/** The router supplies client-side navigation; Elements stay router-agnostic. */
export const LinkProvider = LinkContext.Provider;
export function AppLink(props: AppLinkProps) {
  const Link = useContext(LinkContext);
  return <Link {...props} />;
}

import React from "react";
import { getInitials } from "../utils/clinical";

interface Props {
  name: string;
  avatarUrl?: string | null;
  size?: "sm" | "md" | "lg";
}

export const AvatarBadge: React.FC<Props> = ({ name, avatarUrl, size = "sm" }) => {
  if (avatarUrl) {
    return (
      <img
        src={avatarUrl}
        alt={name}
        className={`avatar-circle avatar-img ${size}`}
      />
    );
  }
  return <span className={`avatar-circle ${size}`}>{getInitials(name)}</span>;
};

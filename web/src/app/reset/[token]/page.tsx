"use client";

import { useParams } from "next/navigation";

import { ResetForm } from "../../../reset/ResetForm";

export default function Reset() {
  const { token } = useParams<{ token: string }>();
  return (
    <main id="main" className="login-page">
      <ResetForm token={decodeURIComponent(token)} />
    </main>
  );
}

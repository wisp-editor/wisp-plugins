'use client';
import { useState, useEffect } from 'react';
import { Badge } from '@audit/ui';
import { greeting } from '@audit/shared';

export default function Page() {
  const [caption, setCaption] = useState(greeting('Wisp'));
  useEffect(() => {
    fetch('/greeting')
      .then((response) => response.text())
      .then(setCaption);
  }, []);
  async function load() {
    const response = await fetch('http://127.0.0.1:4312/API');
    setCaption(await response.text());
  }
  return (
    <button onClick={load}>
      <Badge caption={caption} />
    </button>
  );
}

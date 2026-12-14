import { useState, useEffect } from 'react';
import { Badge } from '@audit/ui';

export default function Home() {
  const [caption, setCaption] = useState('Wisp');
  useEffect(() => {
    fetch('/greeting')
      .then((response) => response.text())
      .then(setCaption);
  }, []);
  return <Badge caption={caption} />;
}

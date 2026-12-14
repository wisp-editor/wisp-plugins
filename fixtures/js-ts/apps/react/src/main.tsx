import { createRoot } from 'react-dom/client';
import { Badge } from '@audit/ui';

const root = createRoot(document.getElementById('app')!);
root.render(<Badge caption="Wisp" />);

import { render } from "solid-js/web";
import { Badge } from "./Badge";

function App() {
  return <Badge caption="Solid" />;
}

render(() => <App />, document.getElementById("app")!);

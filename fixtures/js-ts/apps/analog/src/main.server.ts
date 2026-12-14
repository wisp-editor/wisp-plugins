import { render } from '@analogjs/router/server';
import { provideServerRendering } from '@angular/platform-server';
import { App, config } from './app/app';

export default render(App, {
  providers: [...config.providers, provideServerRendering()],
});

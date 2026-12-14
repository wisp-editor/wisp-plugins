import { afterNextRender, Component, signal } from '@angular/core';

@Component({
  template: '<h1>Welcome to {{ name() }}</h1>',
})
export default class Home {
  readonly name = signal('Wisp');
  constructor() {
    afterNextRender(async () => {
      const response = await fetch('/api/greeting');
      this.name.set(await response.text());
    });
  }
}

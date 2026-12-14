import { Component } from '@angular/core';
import { RouterOutlet } from '@angular/router';
import { provideFileRouter } from '@analogjs/router';

@Component({
  selector: 'audit-app',
  imports: [RouterOutlet],
  template: '<router-outlet />',
})
export class App {}

export const config = { providers: [provideFileRouter()] };

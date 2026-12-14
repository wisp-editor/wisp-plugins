import { Component } from '@angular/core';
import { bootstrapApplication } from '@angular/platform-browser';
import { greeting } from '@audit/shared';

@Component({ selector: 'audit-root', templateUrl: './app.component.html' })
export class AppComponent {
  greet = greeting;
}

bootstrapApplication(AppComponent);

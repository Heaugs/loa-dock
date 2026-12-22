import { mount } from "svelte";
import "../app.css";
import App from "./app.svelte";

document.addEventListener("contextmenu", (event) => event.preventDefault());

mount(App, { target: document.getElementById("app")! });

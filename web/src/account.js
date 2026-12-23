"use strict";
const el=id=>document.getElementById(id);
function message(text,error=false){
  el("msg").className=error?"bad":"";
  el("msg").textContent=text;
}
let busy=false;
async function call(op,data={}){
  if(busy)return;
  busy=true;
  document.querySelectorAll("button").forEach(b=>b.disabled=true);
  try{
    const res=await fetch("./account-api",{method:"POST",headers:{"Content-Type":"application/json","X-Airhand-Account":"1"},body:JSON.stringify({op,...data})});
    if(res.status===401){
      if(op!=="list")return location.reload();
      el("login").hidden=false;
      el("signin").elements.name.focus();
      return message("");
    }
    if(res.status===409)return location.reload();
    if(!res.ok)throw Error("服务繁忙，请稍后重试");
    const state=await res.json();
    if(state.error)throw Error(state.error);
    if(state.signedOut||op==="login"){
      localStorage.setItem("airhand.account.changed",String(Date.now()));
      return location.replace("./");
    }
    if(op!=="list"){
      el("create").reset();
      el("reset").hidden=true;
      el("reset").reset();
    }
    document.querySelector("main").className="";
    el("profile").hidden=el("nav").hidden=false;
    el("me").textContent=state.name+(state.admin?" · 管理员":" · 普通用户");
    el("admin").hidden=!state.admin;
    el("users").replaceChildren(...state.users.map(row));
    message(op==="list"?"":"已保存");
  }catch(e){message(e.message,true)}
  finally{busy=false;document.querySelectorAll("button").forEach(b=>b.disabled=false)}
}
function row({name,enabled}){
  const line=document.createElement("div"),nav=document.createElement("nav"),label=document.createElement("span");
  line.className="line";
  label.textContent=name;
  const status=document.createElement("small");
  status.textContent=name==="airhand"?"管理员":enabled?"已启用":"已禁用";
  label.append(status);line.append(label,nav);
  if(name==="airhand")return line;
  function button(title,fn,danger=false){
    const b=document.createElement("button");b.textContent=title;b.onclick=fn;
    if(danger)b.className="danger";
    nav.append(b);
  }
  button("重置密码",()=>{
    const form=el("reset");form.hidden=false;form.reset();
    form.elements.name.value=name;form.elements.password.focus();
  });
  button(enabled?"禁用":"启用",()=>{
    if(!enabled||confirm("禁用 "+name+" 并断开该用户所有网页会话？"))call(enabled?"disable":"enable",{name});
  });
  button("删除",()=>{if(confirm("永久删除 "+name+"？同名重建后需要重新配对。"))call("delete",{name})},true);
  return line;
}
for(const id of ["signin","password","create","reset"]){
  el(id).onsubmit=e=>{
    e.preventDefault();
    const data=Object.fromEntries(new FormData(e.target));
    if(id==="password"&&data.password!==data.repeat)return message("两次输入的密码不一致",true);
    delete data.repeat;
    if(id==="reset"&&!confirm("重置密码并退出该用户全部会话？"))return;
    call(id==="signin"?"login":id,data);
  };
}
el("cancel").onclick=()=>{el("reset").reset();el("reset").hidden=true};
el("logout").onclick=()=>call("logout");
addEventListener("storage",e=>{if(e.key==="airhand.account.changed")location.reload()});
call("list");

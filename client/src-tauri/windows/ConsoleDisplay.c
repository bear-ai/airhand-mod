#define UNICODE
#define _UNICODE
#include <windows.h>
#include <stdio.h>
#include <stdlib.h>
#include <conio.h>
static void pause_exit(void){puts("按任意键退出。");_getch();}
static DEVMODEW modes[128];
int main(void){
 SetConsoleOutputCP(CP_UTF8);
 atexit(pause_exit);
 DWORD id=0;
 if(!ProcessIdToSessionId(GetCurrentProcessId(),&id)||id!=WTSGetActiveConsoleSessionId()||GetSystemMetrics(SM_REMOTESESSION)){
  puts("请断开 Windows App，再用 Airhand 登录控制台后运行本工具。"); return 1;
 }
 DEVMODEW old={0};old.dmSize=sizeof(old);
 if(!EnumDisplaySettingsW(NULL,ENUM_CURRENT_SETTINGS,&old)){puts("读取主显示器失败。");return 2;}
 printf("Windows 控制台主显示器  %lu x %lu\n",old.dmPelsWidth,old.dmPelsHeight);
 puts("仅列出显卡驱动支持的更高分辨率。推荐先试 1920 x 1080 或 2560 x 1440。");
 int n=0;
 for(DWORD i=0;n<128;i++){
  DEVMODEW d={0};d.dmSize=sizeof(d);
  if(!EnumDisplaySettingsW(NULL,i,&d))break;
  if(d.dmBitsPerPel!=old.dmBitsPerPel||d.dmPelsWidth<=old.dmPelsWidth||d.dmPelsHeight<old.dmPelsHeight||
     d.dmPelsWidth>5120||d.dmPelsHeight>2880||d.dmDisplayOrientation!=old.dmDisplayOrientation||(d.dmDisplayFlags&DM_INTERLACED))continue;
  int k=0;while(k<n&&(modes[k].dmPelsWidth!=d.dmPelsWidth||modes[k].dmPelsHeight!=d.dmPelsHeight))k++;
  if(k<n&&d.dmDisplayFrequency!=old.dmDisplayFrequency)continue;
  if(ChangeDisplaySettingsW(&d,CDS_TEST)!=DISP_CHANGE_SUCCESSFUL)continue;
  modes[k]=d;if(k==n)n++;
 }
 if(!n){puts("驱动没有提供更高模式。请改用 Airhand 虚拟屏或扩展屏。");return 0;}
 for(int i=0;i<n;i++)printf("%2d   %lu x %lu\n",i+1,modes[i].dmPelsWidth,modes[i].dmPelsHeight);
 puts("输入编号后按回车试用 30 秒。输入 0 退出。");
 char buf[32];if(!fgets(buf,sizeof(buf),stdin))return 0;
 long k=strtol(buf,NULL,10);if(k<1||k>n||id!=WTSGetActiveConsoleSessionId())return 0;
 DEVMODEW chosen=modes[k-1];
 if(ChangeDisplaySettingsW(&chosen,0)!=DISP_CHANGE_SUCCESSFUL){puts("试用失败。");return 3;}
 puts("确认显示正常后按 Y 保存。按 Esc 或等待 30 秒还原。请勿关闭窗口。");
 ULONGLONG end=GetTickCount64()+30000;
 while(GetTickCount64()<end && id==WTSGetActiveConsoleSessionId()){
  if(_kbhit()){
   int c=_getch();if(c==27)break;
   if(c=='y'||c=='Y'){
    if(ChangeDisplaySettingsW(&chosen,CDS_UPDATEREGISTRY)==DISP_CHANGE_SUCCESSFUL){
     puts("Windows 已接受该显示模式。");return 0;
    }
    puts("无法保存。");break;
   }
  }
  Sleep(100);
 }
 if(ChangeDisplaySettingsW(&old,0)!=DISP_CHANGE_SUCCESSFUL){puts("还原失败，请通过 Windows App 重新连接并检查显示设置。");return 4;}
 puts("已还原。");return 0;
}

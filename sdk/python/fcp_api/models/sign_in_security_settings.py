from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from typing import cast

if TYPE_CHECKING:
  from ..models.sip_block_settings import SipBlockSettings
  from ..models.web_lockout_settings import WebLockoutSettings





T = TypeVar("T", bound="SignInSecuritySettings")



@_attrs_define
class SignInSecuritySettings:
    """ The platform's sign-in security: one row.

        Attributes:
            sip (SipBlockSettings): How a node blocks a source that keeps failing SIP authentication.
            web (WebLockoutSettings): How the web and API lock an account that keeps failing sign-in.
     """

    sip: SipBlockSettings
    web: WebLockoutSettings
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        from ..models.sip_block_settings import SipBlockSettings # noqa: PLC0415
        from ..models.web_lockout_settings import WebLockoutSettings # noqa: PLC0415
        sip = self.sip.to_dict()

        web = self.web.to_dict()


        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
            "sip": sip,
            "web": web,
        })

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        from ..models.sip_block_settings import SipBlockSettings # noqa: PLC0415
        from ..models.web_lockout_settings import WebLockoutSettings # noqa: PLC0415
        d = dict(src_dict)
        sip = SipBlockSettings.from_dict(d.pop("sip"))




        web = WebLockoutSettings.from_dict(d.pop("web"))




        sign_in_security_settings = cls(
            sip=sip,
            web=web,
        )


        sign_in_security_settings.additional_properties = d
        return sign_in_security_settings

    @property
    def additional_keys(self) -> list[str]:
        return list(self.additional_properties.keys())

    def __getitem__(self, key: str) -> Any:
        return self.additional_properties[key]

    def __setitem__(self, key: str, value: Any) -> None:
        self.additional_properties[key] = value

    def __delitem__(self, key: str) -> None:
        del self.additional_properties[key]

    def __contains__(self, key: str) -> bool:
        return key in self.additional_properties

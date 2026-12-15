from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..models.snmp_auth import SnmpAuth
from ..models.snmp_privacy import SnmpPrivacy






T = TypeVar("T", bound="SnmpUserView")



@_attrs_define
class SnmpUserView:
    """ A v3 user as the API shows it: no passwords.

        Attributes:
            name (str):
            auth (SnmpAuth): How a v3 user's messages are authenticated. MD5 is not offered
                (`docs/SNMP.md` §6 Q12).
            privacy (SnmpPrivacy): How a v3 user's messages are encrypted; DES is not offered.
     """

    name: str
    auth: SnmpAuth
    privacy: SnmpPrivacy
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        name = self.name

        auth = self.auth.value

        privacy = self.privacy.value


        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
            "name": name,
            "auth": auth,
            "privacy": privacy,
        })

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        d = dict(src_dict)
        name = d.pop("name")

        auth = SnmpAuth(d.pop("auth"))




        privacy = SnmpPrivacy(d.pop("privacy"))




        snmp_user_view = cls(
            name=name,
            auth=auth,
            privacy=privacy,
        )


        snmp_user_view.additional_properties = d
        return snmp_user_view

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

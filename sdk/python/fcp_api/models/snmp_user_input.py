from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..models.snmp_auth import SnmpAuth
from ..models.snmp_privacy import SnmpPrivacy
from ..types import UNSET, Unset
from typing import cast






T = TypeVar("T", bound="SnmpUserInput")



@_attrs_define
class SnmpUserInput:
    """ A v3 user to keep. A password absent or null keeps the one there is.

        Attributes:
            name (str):
            auth (SnmpAuth | Unset): How a v3 user's messages are authenticated. MD5 is not offered
                (`docs/SNMP.md` §6 Q12).
            auth_password (None | str | Unset):
            privacy (SnmpPrivacy | Unset): How a v3 user's messages are encrypted; DES is not offered.
            privacy_password (None | str | Unset):
     """

    name: str
    auth: SnmpAuth | Unset = UNSET
    auth_password: None | str | Unset = UNSET
    privacy: SnmpPrivacy | Unset = UNSET
    privacy_password: None | str | Unset = UNSET
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        name = self.name

        auth: str | Unset = UNSET
        if not isinstance(self.auth, Unset):
            auth = self.auth.value


        auth_password: None | str | Unset
        if isinstance(self.auth_password, Unset):
            auth_password = UNSET
        else:
            auth_password = self.auth_password

        privacy: str | Unset = UNSET
        if not isinstance(self.privacy, Unset):
            privacy = self.privacy.value


        privacy_password: None | str | Unset
        if isinstance(self.privacy_password, Unset):
            privacy_password = UNSET
        else:
            privacy_password = self.privacy_password


        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
            "name": name,
        })
        if auth is not UNSET:
            field_dict["auth"] = auth
        if auth_password is not UNSET:
            field_dict["auth_password"] = auth_password
        if privacy is not UNSET:
            field_dict["privacy"] = privacy
        if privacy_password is not UNSET:
            field_dict["privacy_password"] = privacy_password

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        d = dict(src_dict)
        name = d.pop("name")

        _auth = d.pop("auth", UNSET)
        auth: SnmpAuth | Unset
        if isinstance(_auth,  Unset):
            auth = UNSET
        else:
            auth = SnmpAuth(_auth)




        def _parse_auth_password(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        auth_password = _parse_auth_password(d.pop("auth_password", UNSET))


        _privacy = d.pop("privacy", UNSET)
        privacy: SnmpPrivacy | Unset
        if isinstance(_privacy,  Unset):
            privacy = UNSET
        else:
            privacy = SnmpPrivacy(_privacy)




        def _parse_privacy_password(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        privacy_password = _parse_privacy_password(d.pop("privacy_password", UNSET))


        snmp_user_input = cls(
            name=name,
            auth=auth,
            auth_password=auth_password,
            privacy=privacy,
            privacy_password=privacy_password,
        )


        snmp_user_input.additional_properties = d
        return snmp_user_input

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

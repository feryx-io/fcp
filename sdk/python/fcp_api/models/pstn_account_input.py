from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..models.pstn_provider_kind import PstnProviderKind
from ..types import UNSET, Unset
from typing import cast

if TYPE_CHECKING:
  from ..models.pstn_account_settings import PstnAccountSettings
  from ..models.pstn_credentials_input import PstnCredentialsInput





T = TypeVar("T", bound="PstnAccountInput")



@_attrs_define
class PstnAccountInput:
    """ An account to make or change.

        Attributes:
            name (str):
            provider (None | PstnProviderKind | Unset):
            credentials (None | PstnCredentialsInput | Unset):
            settings (None | PstnAccountSettings | Unset):
     """

    name: str
    provider: None | PstnProviderKind | Unset = UNSET
    credentials: None | PstnCredentialsInput | Unset = UNSET
    settings: None | PstnAccountSettings | Unset = UNSET
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        from ..models.pstn_account_settings import PstnAccountSettings # noqa: PLC0415
        from ..models.pstn_credentials_input import PstnCredentialsInput # noqa: PLC0415
        name = self.name

        provider: None | str | Unset
        if isinstance(self.provider, Unset):
            provider = UNSET
        elif isinstance(self.provider, PstnProviderKind):
            provider = self.provider.value
        else:
            provider = self.provider

        credentials: dict[str, Any] | None | Unset
        if isinstance(self.credentials, Unset):
            credentials = UNSET
        elif isinstance(self.credentials, PstnCredentialsInput):
            credentials = self.credentials.to_dict()
        else:
            credentials = self.credentials

        settings: dict[str, Any] | None | Unset
        if isinstance(self.settings, Unset):
            settings = UNSET
        elif isinstance(self.settings, PstnAccountSettings):
            settings = self.settings.to_dict()
        else:
            settings = self.settings


        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
            "name": name,
        })
        if provider is not UNSET:
            field_dict["provider"] = provider
        if credentials is not UNSET:
            field_dict["credentials"] = credentials
        if settings is not UNSET:
            field_dict["settings"] = settings

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        from ..models.pstn_account_settings import PstnAccountSettings # noqa: PLC0415
        from ..models.pstn_credentials_input import PstnCredentialsInput # noqa: PLC0415
        d = dict(src_dict)
        name = d.pop("name")

        def _parse_provider(data: object) -> None | PstnProviderKind | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            try:
                if not isinstance(data, str):
                    raise TypeError()
                provider_type_0 = PstnProviderKind(data)



                return provider_type_0
            except (TypeError, ValueError, AttributeError, KeyError):
                pass
            return cast(None | PstnProviderKind | Unset, data)

        provider = _parse_provider(d.pop("provider", UNSET))


        def _parse_credentials(data: object) -> None | PstnCredentialsInput | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            try:
                if not isinstance(data, dict):
                    raise TypeError()
                credentials_type_0 = PstnCredentialsInput.from_dict(data)



                return credentials_type_0
            except (TypeError, ValueError, AttributeError, KeyError):
                pass
            return cast(None | PstnCredentialsInput | Unset, data)

        credentials = _parse_credentials(d.pop("credentials", UNSET))


        def _parse_settings(data: object) -> None | PstnAccountSettings | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            try:
                if not isinstance(data, dict):
                    raise TypeError()
                settings_type_0 = PstnAccountSettings.from_dict(data)



                return settings_type_0
            except (TypeError, ValueError, AttributeError, KeyError):
                pass
            return cast(None | PstnAccountSettings | Unset, data)

        settings = _parse_settings(d.pop("settings", UNSET))


        pstn_account_input = cls(
            name=name,
            provider=provider,
            credentials=credentials,
            settings=settings,
        )


        pstn_account_input.additional_properties = d
        return pstn_account_input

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
